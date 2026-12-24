// Purpose: Check an upload on the host, install its files and activate the session.
// Invariants: A dry run changes nothing. Activation can be repeated for the same epoch.
// Outbound module/file tree:
// src/cli/cloud_move/receive.rs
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
// ├── src/cli/cloud_move.rs
// └── src/cli/cloud_replace.rs
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

use super::{
    ACTIVATION_PENDING, FORMAT_VERSION, MoveManifest, group, inbox_dir, install_session, lineage,
    read_json, record_transferred_accounts, replace, restore_received_repo, session_credentials,
    untar,
};
use crate::{session, storage};

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct ReceiveReport {
    pub(super) session_id: String,
    pub(super) epoch: u64,
    pub(super) messages: usize,
    pub(super) snapshot: Option<String>,
    pub(super) repo_root: Option<String>,
}

/// Stage an incoming move. Does not take ownership: `activate` does.
pub(crate) fn run_receive(dry_run: bool) -> Result<()> {
    let inbox = inbox_dir()?;
    std::fs::create_dir_all(&inbox)?;
    let staging = tempfile::Builder::new()
        .prefix("recv-")
        .tempdir_in(&inbox)?;
    let stage = staging.path();
    let tarball = stage.join("move.tar");
    let mut data = Vec::new();
    std::io::stdin().read_to_end(&mut data)?;
    std::fs::write(&tarball, &data)?;
    untar(&tarball, stage)?;
    if stage.join("group.json").exists() {
        if dry_run {
            bail!("group previews require a group preview manifest");
        }
        return group::receive(staging);
    }
    let report = receive_session(staging, dry_run)?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

pub(super) fn check_destination(
    session_id: &str,
    epoch: u64,
    previous: Option<&storage::SessionLease>,
) -> Result<()> {
    if let Some(lease) = previous {
        if lease.epoch >= epoch
            || lease.is_here()
            || matches!(
                lease.away_host.as_deref(),
                Some(ACTIVATION_PENDING | "group-activation-pending" | "return-pending")
            )
        {
            bail!(
                "stale activation for {session_id} at epoch {epoch}; destination has conflicting ownership at epoch {}",
                lease.epoch
            );
        }
    } else if session::session_path(session_id)?.try_exists()? {
        bail!("destination already has an unmanaged session {session_id}");
    }
    Ok(())
}

pub(super) fn receive_session(staging: tempfile::TempDir, dry_run: bool) -> Result<ReceiveReport> {
    let stage = staging.path();
    let manifest: MoveManifest = read_json(&stage.join("manifest.json"))?;
    let _migration_lock = group::lock_sessions(std::slice::from_ref(&manifest.session_id))?;
    group::reject_member_return(&manifest.session_id)?;
    if manifest.format_version != FORMAT_VERSION {
        bail!(
            "move format {} not supported by this jcode (expects {FORMAT_VERSION}); update jcode on the cloud host",
            manifest.format_version
        );
    }
    let previous = storage::read_session_lease(&manifest.session_id);
    if !dry_run
        || previous
            .as_ref()
            .is_some_and(|lease| lease.epoch >= manifest.epoch)
    {
        check_destination(&manifest.session_id, manifest.epoch, previous.as_ref())?;
    }
    let sess: session::Session = read_json(&stage.join("session.json"))?;

    if sess.id != manifest.session_id || sess.migration_epoch != manifest.epoch {
        bail!("transcript does not match the incoming session and epoch");
    }
    let snapshot = match &manifest.repo {
        Some(repo) => {
            if !dry_run {
                replace::reject_owners(Path::new(&repo.root))?;
            }
            group::verify_received_repo(repo, stage, (!dry_run).then_some(&manifest.session_id))?;
            Some(repo.snapshot.clone())
        }
        None => None,
    };

    if !dry_run {
        let dest = inbox_dir()?.join(format!("{}.{}", manifest.session_id, manifest.epoch));
        if dest.try_exists()? {
            // A retry after a source-side abort can carry newer turns. Never
            // evict a staged group or a different source's pending handoff.
            if dest.join("group.json").try_exists()?
                || read_json::<MoveManifest>(&dest.join("manifest.json"))?.source_host
                    != manifest.source_host
            {
                bail!("a different migration already staged this session and epoch");
            }
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(stage, &dest)?;
    }
    Ok(ReceiveReport {
        session_id: manifest.session_id,
        epoch: manifest.epoch,
        messages: sess.messages.len(),
        snapshot,
        repo_root: manifest.repo.map(|r| r.root),
    })
}

/// Take ownership of a staged move: install transcript, todos and memory.
pub(crate) fn run_activate(session_id: &str, epoch: u64) -> Result<()> {
    let dir = inbox_dir()?.join(format!("{session_id}.{epoch}"));
    if dir.join("group.json").exists() || group::is_group_root(session_id, epoch)? {
        return group::activate(session_id, epoch);
    }
    let _migration_lock = group::lock_sessions(&[session_id.to_owned()])?;
    group::reject_member_return(session_id)?;
    let previous = storage::read_session_lease(session_id);
    // A successful activation may have crashed before clearing staging.
    if previous
        .as_ref()
        .is_some_and(|lease| lease.epoch == epoch && lease.is_here())
    {
        eprintln!("{session_id} already active at epoch {epoch}");
        return Ok(());
    }
    let retry = previous.as_ref().filter(|lease| {
        lease.epoch == epoch && lease.away_host.as_deref() == Some(ACTIVATION_PENDING)
    });
    if retry.is_none() {
        check_destination(session_id, epoch, previous.as_ref())?;
    }
    if !dir.is_dir() {
        bail!("no staged move for {session_id} at epoch {epoch}");
    }
    let manifest: MoveManifest = read_json(&dir.join("manifest.json"))?;
    let sess: session::Session = read_json(&dir.join("session.json"))?;
    if sess.id != session_id
        || sess.migration_epoch != epoch
        || manifest.session_id != session_id
        || manifest.epoch != epoch
    {
        bail!("staged transcript identity or epoch mismatch");
    }
    if let Some(account) = &manifest.auth_account {
        let credentials =
            session_credentials(&sess)?.context("staged session lost its OAuth route")?;
        if credentials.provider() != account.provider || credentials.label() != account.label {
            bail!("staged OAuth account does not match the session route");
        }
    }
    let mut lease = storage::SessionLease {
        session_id: session_id.to_string(),
        epoch,
        away_host: Some(ACTIVATION_PENDING.into()),
        repo_root: manifest.repo.as_ref().map(|r| r.root.clone()),
        last_sync_snapshot: manifest.repo.as_ref().map(|r| r.snapshot.clone()),
        last_sync_head: manifest.repo.as_ref().map(|r| r.head.clone()),
        updated_at: chrono::Utc::now().to_rfc3339(),
    };
    if retry.is_some_and(|old| {
        old.repo_root != lease.repo_root
            || old.last_sync_snapshot != lease.last_sync_snapshot
            || old.last_sync_head != lease.last_sync_head
    }) {
        bail!("staged checkout does not match pending activation");
    }
    if let Some(repo) = &manifest.repo {
        restore_received_repo(
            repo,
            &dir,
            session_id,
            |old| Some(old) == retry && old.session_id == session_id,
            || group::write_lease(&lease),
        )?;
    } else {
        group::write_lease(&lease)?;
    }
    record_transferred_accounts(session_id, &manifest.auth_accounts)?;
    let mut sess = sess;
    lineage::bind_local_session(&mut sess, &manifest.auth_accounts)?;
    install_session(&sess, &dir)?;
    lease.away_host = None;
    group::write_lease(&lease)?;
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("activated {session_id} at epoch {epoch}");
    Ok(())
}
