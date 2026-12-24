// Purpose: Bring a session back, merge its repository and take over the lease.
// Invariants: The completion receipt is saved before the local lease changes, so a retry can finish the return.
// Outbound module/file tree:
// src/cli/cloud_move/return_session.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── src/cli/cloud_group.rs
// ├── src/cli/cloud_lineage.rs
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::{
    CloudAuthBaseline, MoveManifest, SNAPSHOT_REF_PREFIX, Target, append_system_notice,
    baseline_path, group, import_return_credentials, install_session, lineage, local_host_label,
    merge_back, read_json, resolve_session_id, retry_ssh, return_state_path, step, untar,
    write_return_state,
};
use crate::{session, storage};

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ReturnReport {
    pub session_id: String,
    pub host: String,
    pub epoch: u64,
    pub messages: usize,
    pub merge: MergeOutcome,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub(crate) enum MergeOutcome {
    NoRepo,
    Unchanged,
    RefsOnly {
        cloud_snapshot: String,
    },
    Applied {
        cloud_snapshot: String,
        branch: Option<String>,
        head: String,
    },
    Conflicts {
        cloud_snapshot: String,
        files: Vec<String>,
    },
}

pub(crate) fn run_return(
    session_ref: Option<&str>,
    target: &Target,
    refs_only: bool,
    keep_local_auth: bool,
) -> Result<ReturnReport> {
    let session_id = resolve_session_id(session_ref)?;
    group::reject_member_return(&session_id)?;
    let _migration_lock = group::lock_sessions(std::slice::from_ref(&session_id))?;
    let mut lease = storage::read_session_lease(&session_id)
        .with_context(|| format!("session {session_id} was never moved"))?;
    let receipt_path = return_state_path(&session_id, lease.epoch, "receipt.json")?;
    if lease.is_here() && receipt_path.exists() {
        let report: ReturnReport = read_json(&receipt_path)?;
        complete_remote_return(target, &report)?;
        return Ok(report);
    }
    let host = match (&lease.away_host, &target.host) {
        (Some(away), _) => away.clone(),
        (None, _) => bail!("session {session_id} already lives here"),
    };
    // A previous cancellation may have succeeded without a reply. Reconcile
    // that exact epoch before asking the cloud for a fresh export.
    if return_state_path(&session_id, lease.epoch + 1, "cancel-pending")?.try_exists()? {
        cancel_remote_return(target, &host, &mut lease)?;
    }
    let epoch = lease.epoch + 1;
    // Keep local pins without migrating credential stores or trusting receiver UUIDs.
    let local_pins = if keep_local_auth && session::session_path(&session_id)?.try_exists()? {
        session::Session::load(&session_id)?.account_pins
    } else {
        Default::default()
    };

    // ---- export (cloud stops owning at `epoch`) --------------------------
    step("export", &format!("collecting the session from `{host}`"));
    let epoch_arg = epoch.to_string();
    let completion_supported = completion_supported(target, &host)?;
    let bytes = retry_ssh(&host, "export", || {
        let mut args = vec![
            "cloud",
            "export",
            "--session",
            &session_id,
            "--epoch",
            &epoch_arg,
        ];
        if completion_supported {
            args.push("--require-completion");
        }
        target.run_remote(&host, &args, None)
    })?;
    let staging = tempfile::Builder::new()
        .prefix("jcode-cloud-return-")
        .tempdir()?;
    let stage = staging.path();
    let tarball = stage.join("return.tar");
    std::fs::write(&tarball, &bytes)?;
    untar(&tarball, stage)?;
    let manifest: MoveManifest = read_json(&stage.join("manifest.json"))?;
    if manifest.session_id != session_id || manifest.epoch != epoch {
        bail!("cloud returned the wrong session/epoch");
    }
    // Older hosts do not implement completion and use the historical returned
    // lease. Only opt in when the archive explicitly advertises this protocol.
    let requires_completion = stage.join("return-completion-v1").is_file();

    // The cloud has stopped running turns, so export its final refreshed tokens.
    // On conflict, restore cloud ownership rather than strand the conversation.
    // The local departure record is authoritative, including when returning
    // from an older host that does not retain the multi-account manifest field.
    // Never import unrelated accounts selected or injected on the remote host.
    let departure_path = baseline_path(&session_id)?;
    let return_accounts = if departure_path.exists() {
        let value: serde_json::Value = read_json(&departure_path)?;
        let baselines = if value.is_array() {
            serde_json::from_value::<Vec<CloudAuthBaseline>>(value)?
        } else {
            vec![serde_json::from_value::<CloudAuthBaseline>(value)?]
        };
        baselines
            .into_iter()
            .map(|baseline| baseline.account)
            .collect::<Vec<_>>()
    } else if manifest.auth_accounts.is_empty() {
        manifest.auth_account.iter().cloned().collect::<Vec<_>>()
    } else {
        manifest.auth_accounts.clone()
    };
    if keep_local_auth {
        step(
            "credentials",
            "keeping local OAuth credentials; cloud credentials will not be imported",
        );
    }
    let returned_records = match stage.join("transferred-accounts.json") {
        path if path.exists() => read_json::<Vec<lineage::TransferredAccount>>(&path)?,
        _ => Vec::new(),
    };
    for account in return_accounts.iter().filter(|_| !keep_local_auth) {
        step(
            "credentials",
            "bringing refreshed OAuth credentials back securely",
        );
        let imported = retry_ssh(&host, "credential return", || {
            let expected = lineage::expected_pin(&returned_records, account)?;
            target.exchange_pinned_credentials(&host, account, None, expected.as_ref())
        })
        .and_then(|bytes| import_return_credentials(&session_id, account, &bytes));
        if let Err(error) = imported {
            if requires_completion {
                write_return_state(
                    &return_state_path(&session_id, epoch, "cancel-pending")?,
                    b"1",
                )?;
            }
            cancel_remote_return(target, &host, &mut lease)?;
            return Err(
                error.context("credential return refused; the session remains on the cloud host. To recover without replacing local OAuth credentials, retry with --keep-local-auth")
            );
        }
    }

    // ---- code: fetch cloud snapshot as refs, then 3-way merge -----------
    let merge = match (&manifest.repo, lease.repo_root.as_deref()) {
        (Some(remote_repo), Some(root)) => {
            step("merge", "bringing cloud git work back");
            merge_back(
                Path::new(root),
                &session_id,
                remote_repo,
                &stage.join("repo.bundle"),
                lease.last_sync_snapshot.as_deref(),
                refs_only,
            )?
        }
        _ => MergeOutcome::NoRepo,
    };

    // ---- conversation: install the cloud transcript ----------------------
    step("session", "installing the cloud transcript locally");
    let mut sess: session::Session = read_json(&stage.join("session.json"))?;
    sess.migration_epoch = epoch;
    if keep_local_auth {
        sess.account_pins = local_pins;
    } else {
        lineage::bind_local_session(&mut sess, &return_accounts)?;
    }
    let merge_note = match &merge {
        MergeOutcome::Conflicts { files, .. } => format!(
            " The cloud work was NOT merged: it conflicts with the local checkout in: {}. The local files are unchanged and contain no conflict markers. The cloud side is `{SNAPSHOT_REF_PREFIX}/{session_id}/cloud`. Merge it before continuing.",
            files.join(", ")
        ),
        MergeOutcome::RefsOnly { cloud_snapshot } => format!(
            " Cloud work was fetched as ref `{SNAPSHOT_REF_PREFIX}/{session_id}/cloud` ({cloud_snapshot}) but not merged into the working tree."
        ),
        MergeOutcome::Applied { .. } => {
            " Cloud commits and uncommitted work were merged into the local checkout.".to_string()
        }
        _ => String::new(),
    };
    append_system_notice(
        &mut sess,
        &format!(
            "Session returned from cloud host `{host}` to local machine `{}` at {}. Same repo path.{merge_note} Processes you started on the cloud host (dev servers, background tasks, terminals) did not come back. Restart anything you still need.",
            local_host_label(),
            chrono::Utc::now().to_rfc3339(),
        ),
    );
    install_session(&sess, stage)?;
    let report = ReturnReport {
        session_id: session_id.clone(),
        host,
        epoch,
        messages: sess.messages.len(),
        merge,
    };
    // Persist the completion receipt before switching the local lease. A retry
    // can acknowledge the remote fence even after a lost SSH response/crash.
    if requires_completion {
        write_return_state(
            &return_state_path(&session_id, epoch, "receipt.json")?,
            &serde_json::to_vec(&report)?,
        )?;
    }
    storage::write_session_lease(&storage::SessionLease {
        session_id: session_id.clone(),
        epoch,
        away_host: None,
        repo_root: lease.repo_root.clone(),
        last_sync_snapshot: manifest.repo.as_ref().map(|r| r.snapshot.clone()),
        last_sync_head: manifest.repo.as_ref().map(|r| r.head.clone()),
        updated_at: chrono::Utc::now().to_rfc3339(),
    })?;
    if let Err(error) = std::fs::remove_file(baseline_path(&session_id)?)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::warn(&format!("Failed to remove cloud baseline: {error}"));
    }
    if requires_completion {
        complete_remote_return(target, &report)?;
    }
    step("done", "session is local again");
    Ok(report)
}

/// Whether the host can confirm a finished return. Only an unknown command
/// means an older host: guessing "no" would drop the checkout protection.
pub(super) fn completion_supported(target: &Target, host: &str) -> Result<bool> {
    match retry_ssh(host, "completion probe", || {
        target.run_remote(host, &["cloud", "complete-return", "--help"], None)
    }) {
        Ok(_) => Ok(true),
        Err(error) if error.to_string().contains("unrecognized") => Ok(false),
        Err(error) => Err(error.context("could not check how the cloud host completes a return")),
    }
}

fn cancel_remote_return(
    target: &Target,
    host: &str,
    lease: &mut storage::SessionLease,
) -> Result<()> {
    let epoch = lease.epoch + 1;
    retry_ssh(host, "cancel return", || {
        target.run_remote(
            host,
            &[
                "cloud",
                "cancel-return",
                "--session",
                &lease.session_id,
                "--epoch",
                &epoch.to_string(),
            ],
            None,
        )
    })
    .context("cloud cancellation unconfirmed; retry the same cloud return to recover")?;
    lease.epoch = epoch;
    group::write_lease(lease)
}

fn complete_remote_return(target: &Target, report: &ReturnReport) -> Result<()> {
    retry_ssh(&report.host, "complete return", || {
        target.run_remote(&report.host, &[
            "cloud", "complete-return", "--session", &report.session_id,
            "--epoch", &report.epoch.to_string(),
        ], None)
    }).with_context(|| format!(
        "session is safely local, but the cloud checkout remains protected; upgrade the cloud jcode if needed, then retry `jcode cloud return --session {} --refs-only` to finish recovery",
        report.session_id
    ))?;
    Ok(())
}
