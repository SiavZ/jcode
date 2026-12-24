// Purpose: Pack the cloud session and its repository for the return trip.
// Invariants: A session with a running turn is not exported.
// Outbound module/file tree:
// src/cli/cloud_move/export.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── src/cli/cloud_group.rs
// ├── src/cli/cloud_lineage.rs
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

use super::{
    CloudAccount, FORMAT_VERSION, MoveManifest, create_repo_bundle, describe_local_only_state, git,
    group, lineage, local_host_label, oauth_selection, prepare_repo_snapshot, return_state_path,
    stage_todo_state, tar_dir, write_return_state,
};
use crate::{session, storage};

/// Hand the session back: stop owning it here, snapshot repo, stream tarball.
pub(crate) fn run_export(session_id: &str, epoch: u64, require_completion: bool) -> Result<()> {
    let bytes = export_return_archive(session_id, epoch, require_completion)?;
    std::io::stdout().write_all(&bytes)?;
    std::io::stdout().flush()?;
    Ok(())
}

pub(super) fn export_return_archive(
    session_id: &str,
    epoch: u64,
    require_completion: bool,
) -> Result<Vec<u8>> {
    group::reject_member_return(session_id)?;
    let _migration_lock = group::lock_sessions(&[session_id.to_owned()])?;
    let lease = storage::read_session_lease(session_id)
        .with_context(|| format!("session {session_id} is not a migrated session on this host"))?;
    // A retried export after a dropped connection finds this host already
    // released at the same epoch. Replay the durable original archive, never
    // snapshot a checkout which may have been replaced since the first export.
    let re_export = lease.epoch == epoch
        && matches!(
            lease.away_host.as_deref(),
            Some("returned" | "return-pending" | "returned-complete")
        );
    if !re_export && !lease.is_here() {
        bail!("session {session_id} does not live on this host");
    }
    if !re_export && epoch <= lease.epoch {
        bail!("stale export epoch {epoch} (host is at {})", lease.epoch);
    }
    let archive_path = return_state_path(session_id, epoch, "export.tar")?;
    if re_export && archive_path.exists() {
        return Ok(std::fs::read(&archive_path)?);
    }
    if lease.away_host.as_deref() == Some("returned-complete") {
        bail!(
            "completed cloud return archive is missing; refusing to snapshot a possibly replaced checkout"
        );
    }
    let ownership = session::Session::lock_persistence(session_id)?;
    if storage::streaming_session_ids().contains(&session_id.to_string()) {
        bail!(
            "session {session_id} is mid-turn on the cloud host; wait for the turn to finish (or cancel it) and retry"
        );
    }
    // Stop owning first so nothing new lands after the snapshot.
    storage::write_session_lease(&storage::SessionLease {
        away_host: Some(
            if require_completion {
                "return-pending"
            } else {
                "returned"
            }
            .to_string(),
        ),
        epoch,
        updated_at: chrono::Utc::now().to_rfc3339(),
        ..lease.clone()
    })?;
    drop(ownership);
    let result = (|| -> Result<Vec<u8>> {
        let mut sess = session::Session::load(session_id).context("load cloud return session")?;
        let transferred = lineage::transferred_accounts(session_id)?;
        lineage::restore_departure_route(&mut sess, &transferred)?;
        let staging = tempfile::Builder::new()
            .prefix("jcode-cloud-export-")
            .tempdir()?;
        let stage = staging.path();
        let working_dir = sess
            .working_dir
            .clone()
            .map(PathBuf::from)
            .or_else(|| lease.repo_root.clone().map(PathBuf::from));
        let repo = match working_dir {
            Some(dir) => {
                let repo = prepare_repo_snapshot(&dir, session_id, stage)
                    .context("snapshot cloud return repository")?;
                if let Some(repo) = &repo {
                    // The laptop sent `last_sync_head` and the snapshot on top
                    // of it, so it already has that history. Shipping the full
                    // repository back made `/local` take over a minute. With
                    // no new commits the base equals HEAD, which the bundle
                    // must still advertise, so exclude its parent instead.
                    let base = lease.last_sync_head.as_deref().and_then(|base| {
                        if base == repo.head {
                            git(
                                Path::new(&repo.root),
                                &["rev-parse", "--verify", "-q", &format!("{base}^")],
                            )
                            .ok()
                        } else {
                            Some(base.to_string())
                        }
                    });
                    create_repo_bundle(repo, session_id, stage, base.as_deref())?;
                }
                repo
            }
            None => None,
        };
        let manifest = MoveManifest {
            format_version: FORMAT_VERSION,
            session_id: session_id.to_string(),
            epoch,
            source_host: local_host_label(),
            target_host: "local".to_string(),
            created_at: chrono::Utc::now().to_rfc3339(),
            repo,
            env: Vec::new(),
            toolchain_hints: Vec::new(),
            not_transferred: describe_local_only_state(session_id),
            mcp_servers: Vec::new(),
            auth_account: oauth_selection(&sess)?.and_then(|(provider, label)| {
                label.map(|label| CloudAccount {
                    provider,
                    label: label.to_owned(),
                })
            }),
            auth_accounts: lineage::account_identities(&transferred),
        };
        std::fs::write(stage.join("session.json"), serde_json::to_vec(&sess)?)?;
        std::fs::write(
            stage.join("transferred-accounts.json"),
            serde_json::to_vec(&transferred)?,
        )?;
        std::fs::write(
            stage.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        stage_todo_state(session_id, stage)?;
        if require_completion {
            std::fs::write(stage.join("return-completion-v1"), b"1")?;
        }
        let tarball = stage.join("return.tar");
        tar_dir(
            stage,
            &tarball,
            &[
                "manifest.json",
                "session.json",
                "transferred-accounts.json",
                "todos.json",
                "todo-state",
                "repo.bundle",
                "return-completion-v1",
            ],
        )?;
        let bytes = std::fs::read(&tarball)?;
        write_return_state(&archive_path, &bytes)?;
        Ok(bytes)
    })();
    match result {
        Ok(bytes) => Ok(bytes),
        Err(error) => {
            // Could not export: keep owning the session here.
            storage::write_session_lease(&lease)?;
            Err(error)
        }
    }
}
