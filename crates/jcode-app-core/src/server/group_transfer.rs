// Purpose: Define group transfer bundles, expand swarm membership and validate lease fences.
// Invariants: Accept only known commands with typed object payloads. Validate IDs, complete membership and epochs before moving ownership.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// └── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
//! Scoped migration control. Preparing a transfer fences durable ownership before
//! releasing the idle reservation. A failed/abandoned transfer is fail-closed:
//! only an explicit abort restores the source leases.
//!
//! Protocol: inspect returns a bundle whose stable transfer_id and expected
//! epochs must be durably journaled before prepare. Prepare accepts selection,
//! destination_host and expected bundle. Reserve precedes destination file
//! installation. Import requires installed sessions at the expected epochs
//! under group-activation-pending leases and does not activate or resume them.
//! The transport commits its receive journal before explicitly clearing those
//! leases. Never abort the source after destination activation was attempted.
use super::swarm_persistence::{self, PersistedSwarmState};
use super::{SessionAgents, SwarmState};
use crate::storage::{self, SessionLease};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

const INBOUND_HOST: &str = "group-activation-pending";
static TRANSFER_OPERATION: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroupTransferSelection {
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub swarm_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupTransferSession {
    pub session_id: String,
    pub epoch: u64,
    pub previous_lease: Option<SessionLease>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupTransferBundle {
    pub version: u32,
    /// Stable identity from inspect, journaled before prepare. Cancellation
    /// tombstones prevent a delayed prepare RPC from fencing an aborted move.
    pub transfer_id: String,
    pub destination_host: String,
    pub sessions: Vec<GroupTransferSession>,
    pub swarms: Vec<PersistedSwarmState>,
}

#[derive(Deserialize)]
struct PrepareRequest {
    #[serde(flatten)]
    selection: GroupTransferSelection,
    destination_host: String,
    expected: GroupTransferBundle,
}

/// The owner-only local socket is also the production cloud-control transport.
/// Keep its exemption from general debug control deliberately narrower than a
/// prefix match: unknown actions and malformed payloads never gain admission.
pub(super) fn is_production_command(command: &str) -> bool {
    let Some((action, json)) = command
        .strip_prefix("group_transfer:")
        .and_then(|rest| rest.split_once(':'))
    else {
        return false;
    };
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(json) else {
        return false;
    };
    if !payload.is_object() {
        return false;
    }
    match action {
        "inspect" => serde_json::from_value::<GroupTransferSelection>(payload).is_ok(),
        "prepare" => serde_json::from_value::<PrepareRequest>(payload).is_ok(),
        "abort" | "reserve" | "import" | "check_import" => {
            serde_json::from_value::<GroupTransferBundle>(payload).is_ok()
        }
        _ => false,
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// Expand to a fixed point: selecting any swarm member includes its entire
/// swarm, coordinator, plan participants/assignees and report-back owners.
fn expand_selection(
    selection: &GroupTransferSelection,
    swarms: &[PersistedSwarmState],
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let mut sessions: BTreeSet<_> = selection.session_ids.iter().cloned().collect();
    let mut selected_swarms: BTreeSet<_> = selection.swarm_ids.iter().cloned().collect();
    ensure!(
        !sessions.is_empty() || !selected_swarms.is_empty(),
        "empty transfer selection"
    );
    loop {
        let before = (sessions.len(), selected_swarms.len());
        for swarm in swarms {
            let related = swarm_session_ids(swarm);
            if selected_swarms.contains(&swarm.swarm_id) || !sessions.is_disjoint(&related) {
                selected_swarms.insert(swarm.swarm_id.clone());
                sessions.extend(related);
            }
        }
        if before == (sessions.len(), selected_swarms.len()) {
            break;
        }
    }
    for id in &sessions {
        ensure!(valid_id(id), "invalid session id: {id}");
    }
    for id in &selected_swarms {
        ensure!(
            swarms.iter().any(|s| &s.swarm_id == id),
            "unknown swarm: {id}"
        );
    }
    Ok((sessions, selected_swarms))
}

fn swarm_session_ids(swarm: &PersistedSwarmState) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    ids.extend(swarm.coordinator_session_id.iter().cloned());
    for member in &swarm.members {
        ids.insert(member.record.session_id.clone());
        ids.extend(member.record.report_back_to_session_id.iter().cloned());
    }
    if let Some(plan) = &swarm.plan {
        ids.extend(plan.participants.iter().cloned());
        ids.extend(
            plan.items
                .iter()
                .filter_map(|item| item.assigned_to.clone()),
        );
        ids.extend(
            plan.task_progress
                .values()
                .filter_map(|progress| progress.assigned_session_id.clone()),
        );
    }
    ids
}

async fn snapshots(state: &SwarmState) -> Vec<PersistedSwarmState> {
    let mut ids = BTreeSet::new();
    ids.extend(state.swarms_by_id.read().await.keys().cloned());
    ids.extend(state.plans.read().await.keys().cloned());
    ids.extend(state.coordinators.read().await.keys().cloned());
    ids.extend(
        state
            .members
            .read()
            .await
            .values()
            .filter_map(|m| m.swarm_id.clone()),
    );
    let mut result = Vec::new();
    for id in ids {
        result.push(swarm_persistence::transfer_snapshot(
            &state.load_runtime(&id).await,
        ));
    }
    result
}

fn validate_bundle(bundle: &GroupTransferBundle) -> Result<()> {
    ensure!(bundle.version == 1, "unsupported group transfer version");
    ensure!(
        !bundle.transfer_id.is_empty()
            && bundle
                .transfer_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "invalid transfer id"
    );
    ensure!(
        !bundle.destination_host.trim().is_empty(),
        "destination host is required"
    );
    ensure!(!bundle.sessions.is_empty(), "empty group transfer");
    let mut ids = BTreeSet::new();
    for session in &bundle.sessions {
        ensure!(valid_id(&session.session_id), "invalid session id");
        ensure!(
            ids.insert(session.session_id.clone()),
            "duplicate session id"
        );
        ensure!(session.epoch > 0, "invalid migration epoch");
        if let Some(previous) = &session.previous_lease {
            ensure!(
                previous.session_id == session.session_id
                    && previous.epoch < session.epoch
                    && previous.is_here(),
                "invalid previous lease"
            );
        }
    }
    let mut swarms = HashSet::new();
    let mut storage_paths = HashSet::new();
    let mut members = HashSet::new();
    for swarm in &bundle.swarms {
        ensure!(
            storage_paths.insert(swarm_persistence::state_path(&swarm.swarm_id)),
            "colliding swarm storage keys"
        );
        ensure!(
            !swarm.swarm_id.is_empty() && swarms.insert(swarm.swarm_id.clone()),
            "invalid or duplicate swarm id"
        );
        ensure!(
            swarm_session_ids(swarm).is_subset(&ids),
            "incomplete swarm transfer: {}",
            swarm.swarm_id
        );
        for member in &swarm.members {
            ensure!(
                member.record.swarm_id.as_deref() == Some(&swarm.swarm_id),
                "member swarm mismatch"
            );
            ensure!(
                members.insert(member.record.session_id.clone()),
                "duplicate swarm member"
            );
        }
    }
    Ok(())
}

mod commands;
mod destination;
pub(super) use commands::handle;
#[cfg(test)]
use commands::{admit_transfer, handle_with_gate};
use destination::{import_bundle, validate_destination};

fn verify_source_fence(session: &GroupTransferSession, host: &str) -> Result<()> {
    let lease = read_transfer_lease(&session.session_id)?
        .ok_or_else(|| anyhow::anyhow!("missing transfer fence"))?;
    ensure!(
        lease.epoch == session.epoch && lease.away_host.as_deref() == Some(host),
        "transfer fence changed for {}",
        session.session_id
    );
    Ok(())
}

fn cancellation_path(bundle: &GroupTransferBundle) -> std::path::PathBuf {
    storage::durable_state_dir()
        .join("group-transfers")
        .join(format!("{}.cancelled.json", bundle.transfer_id))
}

pub(super) fn read_transfer_lease(id: &str) -> Result<Option<SessionLease>> {
    ensure!(valid_id(id), "invalid session id");
    let path = storage::session_leases_dir()
        .ok_or_else(|| anyhow::anyhow!("session lease directory unavailable"))?
        .join(format!("{id}.json"));
    if !path.exists() {
        return Ok(None);
    }
    let lease: SessionLease = storage::read_json(&path)?;
    ensure!(lease.session_id == id, "session lease identity mismatch");
    Ok(Some(lease))
}

fn same_preparation(actual: &GroupTransferBundle, expected: &GroupTransferBundle) -> Result<bool> {
    let normalize = |bundle: &GroupTransferBundle| -> Result<serde_json::Value> {
        let mut bundle = bundle.clone();
        bundle
            .sessions
            .sort_by(|a, b| a.session_id.cmp(&b.session_id));
        bundle.swarms.sort_by(|a, b| a.swarm_id.cmp(&b.swarm_id));
        for swarm in &mut bundle.swarms {
            swarm.updated_at_unix_ms = 0;
            swarm
                .members
                .sort_by(|a, b| a.record.session_id.cmp(&b.record.session_id));
            for member in &mut swarm.members {
                member.terminal_since_unix_ms = None;
            }
        }
        Ok(serde_json::to_value(bundle)?)
    };
    Ok(normalize(actual)? == normalize(expected)?)
}

fn transfer_lease(session: &GroupTransferSession, away_host: Option<String>) -> SessionLease {
    SessionLease {
        session_id: session.session_id.clone(),
        epoch: session.epoch,
        away_host,
        repo_root: session
            .previous_lease
            .as_ref()
            .and_then(|l| l.repo_root.clone()),
        last_sync_snapshot: session
            .previous_lease
            .as_ref()
            .and_then(|l| l.last_sync_snapshot.clone()),
        last_sync_head: session
            .previous_lease
            .as_ref()
            .and_then(|l| l.last_sync_head.clone()),
        updated_at: chrono::Utc::now().to_rfc3339(),
    }
}

fn restore_previous(session: &GroupTransferSession) -> Result<()> {
    if let Some(lease) = &session.previous_lease {
        storage::write_session_lease(lease)?;
    } else {
        let path = storage::session_leases_dir()
            .ok_or_else(|| anyhow::anyhow!("session lease directory unavailable"))?
            .join(format!("{}.json", session.session_id));
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "group_transfer_tests.rs"]
mod tests;
