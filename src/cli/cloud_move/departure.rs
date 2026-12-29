// Purpose: Prepare, upload, fence and activate a session on the cloud host.
// Invariants: A failure before the lease is written leaves the session here. After that, local turns stay blocked until activation is confirmed.
// Outbound module/file tree:
// src/cli/cloud_move/departure.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── src/cli/cloud_env.rs
// ├── src/cli/cloud_group.rs
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use super::{
    CloudAccount, CloudAuthBaseline, ENV_ALLOWLIST, FORMAT_VERSION, MoveManifest, MoveReport,
    ReceiveReport, RepoManifest, SNAPSHOT_REF_PREFIX, Target, append_arrival, arrival_notice,
    baseline_path, cloud_accounts, common_remote_commit, configured_mcp_servers,
    create_repo_bundle, credential_fingerprint, dangling_tool_use_ids, describe_local_only_state,
    environment, export_router_credentials, git, group, local_host_label, mark_memory_sent,
    memory_already_sent, prepare_repo_snapshot, read_json, resolve_session_id, retry_ssh,
    session_credentials, stage_todo_state, step, tar_dir, timed_move_stage, toolchain_hints,
};
use crate::auth::transfer;
use crate::{session, storage};

pub(crate) fn run_move(
    session_ref: Option<&str>,
    target: &Target,
    allow_active: bool,
    dry_run: bool,
) -> Result<MoveReport> {
    let host = target.resolve_host()?;
    let session_id = resolve_session_id(session_ref)?;
    group::reject_member_return(&session_id)?;
    let _migration_lock = group::lock_sessions(std::slice::from_ref(&session_id))?;
    let pending = storage::jcode_dir()?
        .join("cloud_activations")
        .join(format!("{session_id}.json"));
    let previous = storage::read_session_lease(&session_id);
    if let Some(lease) = &previous
        && let Some(away) = lease.away_host.as_deref()
    {
        if !dry_run && away == host && pending.try_exists()? {
            let report: MoveReport = read_json(&pending)?;
            if report.epoch != lease.epoch || report.session_id != session_id || report.host != host
            {
                bail!("pending activation does not match the session lease");
            }
            return finish_move(report, target, &pending);
        }
        bail!("session {session_id} already lives on `{away}`. Use `jcode cloud return` first");
    }
    let already_streaming = storage::streaming_session_ids().contains(&session_id);
    if !allow_active && already_streaming {
        bail!(
            "session {session_id} is mid-turn. Wait for the turn to finish, or pass --allow-active when the agent itself is running the move"
        );
    }

    // ---- prepare -------------------------------------------------------
    step("prepare", "checking the cloud host");
    let (staging, source, auth_accounts, epoch, repo, base) = std::thread::scope(|scope| {
        let preflight = scope.spawn(|| target.preflight(&host));
        let prepared = timed_move_stage("local snapshot preparation", || -> Result<_> {
            step("prepare", "snapshotting session, repo and environment");
            let mut sess = session::Session::load(&session_id)
                .with_context(|| format!("load session {session_id}"))?;
            let revision = Sha256::digest(serde_json::to_vec(&sess)?);
            let auth_account = session_credentials(&sess)?.map(|credentials| CloudAccount {
                provider: credentials.provider(),
                label: credentials.label().to_string(),
            });
            if let Some(account) = &auth_account {
                // Pin an implicit OAuth route to the exact account being transferred.
                sess.pin_route(account.route());
            }
            let auth_accounts = cloud_accounts()?;
            let epoch = previous
                .as_ref()
                .map(|lease| lease.epoch)
                .unwrap_or(0)
                .max(sess.migration_epoch)
                + 1;
            let working_dir = sess
                .working_dir
                .clone()
                .map(PathBuf::from)
                .or_else(|| std::env::current_dir().ok())
                .context("session has no working directory")?;
            let staging = tempfile::Builder::new()
                .prefix("jcode-cloud-move-")
                .tempdir()?;
            let stage = staging.path();

            let repo = prepare_repo_snapshot(&working_dir, &session_id, stage)?;
            let not_transferred = describe_local_only_state(&session_id);
            let manifest = MoveManifest {
                format_version: FORMAT_VERSION,
                session_id: session_id.clone(),
                epoch,
                source_host: local_host_label(),
                target_host: host.clone(),
                created_at: chrono::Utc::now().to_rfc3339(),
                repo: repo.clone(),
                env: ENV_ALLOWLIST
                    .iter()
                    .filter_map(|key| jcode_env::var(key).ok().map(|v| (key.to_string(), v)))
                    .collect(),
                toolchain_hints: toolchain_hints(repo.as_ref().map(|r| Path::new(&r.root))),
                not_transferred,
                mcp_servers: configured_mcp_servers(),
                auth_account: auth_account.clone(),
                auth_accounts: auth_accounts.clone(),
            };

            // The shipped transcript: current conversation plus a hidden notice that
            // tells the agent where it now runs and what did not come along.
            sess.migration_epoch = epoch;
            let dangling = dangling_tool_use_ids(&sess);
            append_arrival(&mut sess, &dangling, &host, &arrival_notice(&manifest));
            let session_json = serde_json::to_vec(&sess)?;
            std::fs::write(stage.join("session.json"), &session_json)?;
            std::fs::write(
                stage.join("manifest.json"),
                serde_json::to_vec_pretty(&manifest)?,
            )?;
            stage_todo_state(&session_id, stage)?;
            // Last known account limits, so the cloud UI shows them instantly
            // instead of waiting on fresh usage probes.
            std::fs::write(
                stage.join("limits.json"),
                crate::usage::export_limits_snapshot(),
            )?;
            Ok((
                staging,
                (sess.messages.len(), revision),
                auth_accounts,
                epoch,
                repo,
            ))
        });
        // Probe remote history while the host check is still running. It only
        // reads `git rev-list` on the host, so it need not wait for preflight.
        let history = prepared.as_ref().ok().and_then(|(_, _, _, _, repo)| {
            repo.clone().map(|repo| {
                let host = &host;
                scope.spawn(move || {
                    timed_move_stage("common repository history", || {
                        Ok(common_remote_commit(target, host, &repo))
                    })
                })
            })
        });
        // Always join, including when local preparation failed. Nothing may
        // continue preparing the host after this move returns.
        let checked = preflight
            .join()
            .map_err(|_| anyhow::anyhow!("cloud host preflight thread panicked"))
            .and_then(|result| result);
        let base = history
            .and_then(|handle| handle.join().ok())
            .and_then(|result| result.ok())
            .flatten();
        match (prepared, checked) {
            (Ok((staging, source, accounts, epoch, repo)), Ok(())) => {
                Ok((staging, source, accounts, epoch, repo, base))
            }
            (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(preflight_error)) => Err(error.context(format!(
                "cloud host preflight also failed: {preflight_error:#}"
            ))),
        }
    })?;
    if let Some(repo) = &repo {
        timed_move_stage("repository bundle", || {
            create_repo_bundle(repo, &session_id, staging.path(), base.as_deref())
        })?;
        stage_project_memory(repo, &host, base.is_some(), staging.path())?;
    }
    let tarball = staging.path().join("move.tar");
    timed_move_stage("transfer archive", || {
        tar_dir(
            staging.path(),
            &tarball,
            &[
                "manifest.json",
                "session.json",
                "todos.json",
                "todo-state",
                "project_memory.json",
                "limits.json",
                "repo.bundle",
                "ignored.tar",
            ],
        )
    })?;
    // Keep the temporary archive alive until the move finishes.
    let _staging = staging;

    // ---- transfer + verify ---------------------------------------------
    // Upload and credential transfers are independent SSH round trips, so run
    // them all at once. Credentials go to the host's account store, not the
    // session, and are harmless if the move is later abandoned.
    step("transfer", &format!("uploading to `{host}`"));
    let router = if dry_run {
        None
    } else {
        Some(export_router_credentials()?).filter(|router| !router.is_empty())
    };
    let accounts: &[CloudAccount] = if dry_run { &[] } else { &auth_accounts };
    if !accounts.is_empty() || router.is_some() {
        step(
            "credentials",
            "securely transferring accounts, keys and routing",
        );
    }
    let (out, baselines) = std::thread::scope(|scope| -> Result<_> {
        let router_handle = router.as_ref().map(|router| {
            let host = &host;
            scope.spawn(move || {
                timed_move_stage("router credential transfer", || {
                    retry_ssh(host, "provider key transfer", || {
                        target.send_router_credentials(host, router.as_bytes())
                    })
                })
            })
        });
        let handles: Vec<_> = accounts
            .iter()
            .map(|account| {
                let host = &host;
                scope.spawn(move || -> Result<CloudAuthBaseline> {
                    // Export at send time so a token refreshed by another
                    // local session during snapshotting is not shipped stale.
                    let credentials = transfer::export_cloud_account_at(
                        &storage::jcode_dir()?,
                        account.provider,
                        Some(&account.label),
                    )?;
                    timed_move_stage("credential transfer", || {
                        retry_ssh(host, "credential transfer", || {
                            target.exchange_credentials(host, account, Some(credentials.as_bytes()))
                        })
                    })?;
                    Ok(CloudAuthBaseline {
                        account: account.clone(),
                        fingerprint: credential_fingerprint(&credentials),
                    })
                })
            })
            .collect();
        let out = timed_move_stage("upload and receive", || {
            retry_ssh(&host, "upload", || {
                // Older receivers must reject a preview before any checkout changes.
                let mut args = vec!["cloud", "receive", "--json"];
                if dry_run {
                    args.push("--dry-run");
                }
                target.run_remote(&host, &args, Some(&tarball))
            })
        });
        let baselines = handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| anyhow::anyhow!("credential transfer thread panicked"))?
            })
            .collect::<Result<Vec<_>>>();
        let router_result = router_handle.map(|handle| {
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("router transfer thread panicked"))
                .and_then(|result| result)
        });
        let out = out?;
        let baselines = baselines?;
        if let Some(result) = router_result {
            result?;
        }
        Ok((out, baselines))
    })?;
    let verify: ReceiveReport = serde_json::from_slice(&out).with_context(|| {
        format!(
            "cloud host returned an unexpected receive report: {}",
            String::from_utf8_lossy(&out)
        )
    })?;
    step("verify", "checking the cloud copy matches");
    if verify.session_id != session_id || verify.epoch != epoch {
        bail!("cloud host staged the wrong session/epoch: {verify:?}");
    }
    let (messages, revision) = source;
    if verify.messages != messages {
        bail!(
            "cloud transcript has {} messages, expected {}",
            verify.messages,
            messages
        );
    }
    if let Some(repo) = &repo
        && verify.snapshot.as_deref() != Some(repo.snapshot.as_str())
    {
        bail!(
            "cloud repo snapshot {:?} does not match local {}",
            verify.snapshot,
            repo.snapshot
        );
    }

    let report = MoveReport {
        session_id: session_id.clone(),
        members: Vec::new(),
        excluded_session_ids: Vec::new(),
        host: host.clone(),
        epoch,
        repo_root: repo.as_ref().map(|r| r.root.clone()),
        snapshot: repo.as_ref().map(|r| r.snapshot.clone()),
        dry_run,
        attach_command: format!("jcode cloud attach --session {session_id}"),
        return_command: Some(format!("jcode cloud return --session {session_id}")),
        return_unavailable: None,
    };
    if dry_run {
        step(
            "done",
            "dry run: upload verified, checkout and ownership unchanged",
        );
        return Ok(report);
    }

    // A turn may have finished during upload. Serialize the final comparison
    // with saves until the away lease makes every later save ineligible.
    let ownership = session::Session::lock_persistence(&session_id)?;
    if storage::read_session_lease(&session_id) != previous
        || (!already_streaming && storage::streaming_session_ids().contains(&session_id))
        || Sha256::digest(serde_json::to_vec(
            &session::Session::load_persistence_locked(&session_id, &ownership)?,
        )?) != revision
    {
        bail!("session {session_id} changed during upload; retry the move after the turn finishes");
    }

    // API keys, other providers' token stores and the auto-switch order are
    // one-way: the cloud copy is never imported back.
    storage::write_json_secret(&baseline_path(&session_id)?, &baselines)?;

    // ---- commit ----------------------------------------------------------
    // Persist the retry receipt before fencing the source, including across crashes.
    step("commit", "handing ownership to the cloud host");
    group::durable_json(&pending, &report)?;
    group::write_lease(&storage::SessionLease {
        session_id: session_id.clone(),
        epoch,
        away_host: Some(host.clone()),
        repo_root: repo.as_ref().map(|r| r.root.clone()),
        last_sync_snapshot: repo.as_ref().map(|r| r.snapshot.clone()),
        last_sync_head: repo.as_ref().map(|r| r.head.clone()),
        updated_at: chrono::Utc::now().to_rfc3339(),
    })?;
    drop(ownership);
    let report = finish_move(report, target, &pending)?;
    if let Some(repo) = &repo
        && let Ok(memory) = crate::memory::project_memory_file(Path::new(&repo.working_dir))
        && let Ok(bytes) = std::fs::read(_staging.path().join("project_memory.json"))
    {
        mark_memory_sent(&host, &memory, &bytes);
    }
    Ok(report)
}

/// Project memory can be megabytes and rarely changes between moves. The
/// receiver never overwrites existing memory, so ship it only when it changed
/// since the last move to here. The marker knows only the host name: a rebuilt
/// host shares no history with this checkout and needs the memory again.
pub(super) fn stage_project_memory(
    repo: &RepoManifest,
    host: &str,
    host_has_history: bool,
    stage: &Path,
) -> Result<()> {
    let memory = crate::memory::project_memory_file(Path::new(&repo.working_dir))?;
    if let Ok(bytes) = std::fs::read(&memory)
        && !(host_has_history && memory_already_sent(host, &memory, &bytes))
    {
        std::fs::write(stage.join("project_memory.json"), &bytes)?;
    }
    Ok(())
}

fn finish_move(report: MoveReport, target: &Target, pending: &Path) -> Result<MoveReport> {
    let host = &report.host;
    let session_id = &report.session_id;
    let epoch_arg = report.epoch.to_string();
    timed_move_stage("activation", || {
        retry_ssh(host, "activation", || {
            target.run_remote(
                host,
                &[
                    "cloud",
                    "activate",
                    "--session",
                    session_id,
                    "--epoch",
                    &epoch_arg,
                ],
                None,
            )
        })
    }).with_context(|| format!(
        "activation unconfirmed on `{host}`. Local turns remain blocked. Retry `jcode cloud move --session-only --session {session_id}` with the same cloud target"
    ))?;
    if let Err(error) = std::fs::remove_file(pending) {
        crate::logging::warn(&format!(
            "Could not clear cloud activation receipt: {error}"
        ));
    }
    if let (Some(root), Some(snapshot)) = (&report.repo_root, &report.snapshot) {
        let _ = git(
            Path::new(root),
            &[
                "update-ref",
                &format!("{SNAPSHOT_REF_PREFIX}/{session_id}/base"),
                snapshot,
            ],
        );
        // Ownership has moved. Environment hydration must not turn a successful
        // migration into an apparent failure that invites a second migration.
        if environment::sync_saved(Path::new(root), target).is_err() {
            step(
                "environment",
                "saved environment requirements need attention on the cloud host; the agent can retry through cloud_environment",
            );
        }
    }
    step("done", &format!("session now lives on `{host}`"));
    Ok(report)
}
