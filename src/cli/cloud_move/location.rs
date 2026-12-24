// Purpose: Find where a session runs and list the sessions that are away.
// Invariants: Locations come from the session leases on this machine.
// Outbound module/file tree:
// src/cli/cloud_move/location.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── src/cli/cloud_move.rs
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::Path;

use super::{ACTIVATION_PENDING, git, resolve_session_id};
use crate::storage;

#[derive(Debug, Serialize)]
pub(crate) struct WhereEntry {
    pub session_id: String,
    pub location: String,
    pub epoch: u64,
    pub repo_root: Option<String>,
    pub local_ahead_of_sync: Option<usize>,
}

pub(crate) fn run_where(session_ref: Option<&str>) -> Result<Vec<WhereEntry>> {
    let mut leases = Vec::new();
    if let Some(reference) = session_ref {
        let id = resolve_session_id(Some(reference))?;
        leases.extend(storage::read_session_lease(&id));
    } else if let Some(dir) = storage::session_leases_dir()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            if let Some(stem) = entry.path().file_stem().and_then(|s| s.to_str())
                && let Some(lease) = storage::read_session_lease(stem)
            {
                leases.push(lease);
            }
        }
    }
    Ok(leases
        .into_iter()
        .map(|lease| {
            let ahead = match (&lease.repo_root, &lease.last_sync_head) {
                (Some(root), Some(head)) => git(
                    Path::new(root),
                    &["rev-list", "--count", &format!("{head}..HEAD")],
                )
                .ok()
                .and_then(|s| s.trim().parse().ok()),
                _ => None,
            };
            WhereEntry {
                location: lease
                    .away_host
                    .clone()
                    .unwrap_or_else(|| "local".to_string()),
                session_id: lease.session_id,
                epoch: lease.epoch,
                repo_root: lease.repo_root,
                local_ahead_of_sync: ahead,
            }
        })
        .collect())
}

pub(crate) fn away_host(session_ref: Option<&str>) -> Result<(String, String)> {
    let id = resolve_session_id(session_ref)?;
    let lease = storage::read_session_lease(&id).context("session was never moved")?;
    let host = lease
        .away_host
        .filter(|h| {
            !matches!(
                h.as_str(),
                "returned"
                    | "return-pending"
                    | "returned-complete"
                    | ACTIVATION_PENDING
                    | "group-activation-pending"
            )
        })
        .context("session lives on this machine")?;
    Ok((id, host))
}
