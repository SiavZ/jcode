// Purpose: Serialize inspect, prepare, abort, reserve and import requests for the selected sessions.
// Invariants: Recheck membership under operation locks. Restore partial fences on failure and journal cancellation before releasing leases.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// └── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
use super::*;

/// Operations fence the selected sessions and their complete swarm closure.
/// Unknown-owner mutation remains globally exclusive with transfers. Snapshot
/// expansion is verified again under admission and per-swarm operation locks.
pub(in crate::server) async fn handle(
    cmd: &str,
    sessions: &SessionAgents,
    state: &SwarmState,
) -> Result<Option<String>> {
    handle_with_gate(cmd, sessions, state, crate::runtime_activity::global()).await
}

pub(super) async fn handle_with_gate(
    cmd: &str,
    sessions: &SessionAgents,
    state: &SwarmState,
    gate: &crate::runtime_activity::ActivityGate,
) -> Result<Option<String>> {
    let Some(rest) = cmd.strip_prefix("group_transfer:") else {
        return Ok(None);
    };
    // In particular, abort queues behind a prepare that timed out at its
    // caller. The cancellation tombstone also covers reverse arrival order.
    let _operation = TRANSFER_OPERATION.lock().await;
    let (action, json) = rest
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("group_transfer requires action:JSON"))?;
    let selection: GroupTransferSelection = match action {
        "inspect" => serde_json::from_str(json)?,
        "prepare" => serde_json::from_str::<PrepareRequest>(json)?.selection,
        "abort" | "reserve" | "import" | "check_import" => {
            let bundle: GroupTransferBundle = serde_json::from_str(json)?;
            validate_bundle(&bundle)?;
            GroupTransferSelection {
                session_ids: bundle
                    .sessions
                    .iter()
                    .map(|s| s.session_id.clone())
                    .collect(),
                // Destination swarms may not exist yet. Their complete member
                // sets have already been validated against the bundle sessions.
                swarm_ids: Vec::new(),
            }
        }
        _ => bail!("unknown group_transfer action: {action}"),
    };
    let before = snapshots(state).await;
    let (admitted_ids, _) = expand_selection(&selection, &before)?;
    let _idle = match admit_transfer(gate, &admitted_ids, action, admission_drain_timeout()).await {
        Some(idle) => idle,
        None => bail!(
            "group_transfer action={action} phase=idle_admission: selected sessions or unscoped background tasks are busy; wait for selected turns and callbacks to finish (blocked by: {})",
            gate.busy_summary(&admitted_ids)
        ),
    };
    match action {
        "inspect" | "prepare" => {
            let (selection, host, expected) = if action == "prepare" {
                let request: PrepareRequest = serde_json::from_str(json)?;
                ensure!(
                    !request.destination_host.trim().is_empty(),
                    "destination host is required"
                );
                validate_bundle(&request.expected)?;
                ensure!(
                    !cancellation_path(&request.expected).exists(),
                    "transfer was cancelled; inspect and journal a new transfer"
                );
                (
                    request.selection,
                    request.destination_host,
                    Some(request.expected),
                )
            } else {
                (serde_json::from_str(json)?, String::new(), None)
            };
            let all = snapshots(state).await;
            let (ids, swarm_ids) = expand_selection(&selection, &all)?;
            ensure!(ids == admitted_ids, "swarm changed during admission; retry");
            ensure!(
                storage::session_presence()
                    .iter()
                    .all(|presence| !ids.contains(&presence.session_id)
                        || presence.pid == std::process::id()),
                "a selected session is owned by another daemon/process"
            );
            let mut operation_guards = Vec::new();
            for id in &swarm_ids {
                operation_guards.push(super::super::swarm_operation_lock(id).lock_owned().await);
            }
            let all = snapshots(state).await;
            let (verified_ids, verified_swarms) = expand_selection(&selection, &all)?;
            ensure!(
                ids == verified_ids && swarm_ids == verified_swarms,
                "swarm changed while preparing transfer; retry"
            );
            let mut agents = Vec::new();
            let live = sessions.read().await;
            for id in &ids {
                if let Some(agent) = live.get(id) {
                    agents.push(
                        agent
                            .clone()
                            .try_lock_owned()
                            .map_err(|_| anyhow::anyhow!("session {id} is busy"))?,
                    );
                }
            }
            drop(live);
            if action == "prepare" {
                for agent in &mut agents {
                    agent.ensure_session_lease()?;
                    agent.persist_session_now()?;
                }
            }
            let mut bundle = GroupTransferBundle {
                version: 1,
                transfer_id: expected
                    .as_ref()
                    .map(|bundle| bundle.transfer_id.clone())
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
                destination_host: host,
                sessions: Vec::new(),
                swarms: all
                    .into_iter()
                    .filter(|s| swarm_ids.contains(&s.swarm_id))
                    .collect(),
            };
            for id in &ids {
                let session = crate::server::run_blocking_io(|| crate::session::Session::load(id))?;
                ensure!(
                    session.migration_lease_block().is_none(),
                    "session {id} is not owned here"
                );
                let previous_lease = read_transfer_lease(id)?;
                let epoch = session
                    .migration_epoch
                    .max(previous_lease.as_ref().map_or(0, |l| l.epoch))
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("migration epoch exhausted"))?;
                bundle.sessions.push(GroupTransferSession {
                    session_id: id.clone(),
                    epoch,
                    previous_lease,
                });
            }
            if let Some(expected) = expected {
                ensure!(
                    same_preparation(&bundle, &expected)?,
                    "transfer selection, epochs, leases or swarm state changed since inspect; no sessions fenced"
                );
            }
            if action == "prepare" {
                // No fence is written until all reservations and validation pass.
                let mut installed = Vec::new();
                for (index, session) in bundle.sessions.iter().enumerate() {
                    let lease = SessionLease {
                        session_id: session.session_id.clone(),
                        epoch: session.epoch,
                        away_host: Some(bundle.destination_host.clone()),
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
                    };
                    if let Err(error) = storage::write_session_lease(&lease) {
                        // Restore only leases this attempt actually installed.
                        for index in installed {
                            restore_previous(&bundle.sessions[index])?;
                        }
                        return Err(error);
                    }
                    installed.push(index);
                }
                // Evict only transferred agents. Any outstanding Arc remains
                // harmless because its durable away lease denies turns/saves.
                sessions.retain(|id, _| !ids.contains(id)).await;
                let mut members = state.members.write().await;
                for id in &ids {
                    if let Some(member) = members.get_mut(id) {
                        member.status = "stopped".into();
                        member.detail = Some(format!("migrated to {}", bundle.destination_host));
                    }
                }
                drop(members);
                for id in &swarm_ids {
                    if let Err(error) = swarm_persistence::write_transfer_snapshot(
                        &swarm_persistence::transfer_snapshot(&state.load_runtime(id).await),
                    ) {
                        // The ownership fence, not this advisory stopped status,
                        // is authoritative. Still return the recovery bundle.
                        crate::logging::warn(&format!(
                            "Could not persist migrated swarm status {id}: {error}"
                        ));
                    }
                }
            }
            Ok(Some(serde_json::to_string(&bundle)?))
        }
        "abort" => {
            let bundle: GroupTransferBundle = serde_json::from_str(json)?;
            validate_bundle(&bundle)?;
            for session in &bundle.sessions {
                let current = read_transfer_lease(&session.session_id)?;
                if current != session.previous_lease {
                    verify_source_fence(session, &bundle.destination_host)?;
                }
            }
            storage::write_json_fast(&cancellation_path(&bundle), &bundle)?;
            for session in &bundle.sessions {
                if read_transfer_lease(&session.session_id)? != session.previous_lease {
                    restore_previous(session)?;
                }
            }
            Ok(Some("{\"aborted\":true}".into()))
        }
        "import" => {
            let bundle: GroupTransferBundle = serde_json::from_str(json)?;
            import_bundle(&bundle, sessions, state).await?;
            Ok(Some(serde_json::json!({"imported":bundle.sessions.iter().map(|s| &s.session_id).collect::<Vec<_>>(),"resumed":[]}).to_string()))
        }
        "check_import" => {
            let bundle: GroupTransferBundle = serde_json::from_str(json)?;
            validate_destination(&bundle, sessions, state).await?;
            Ok(Some("{\"ready\":true}".into()))
        }
        "reserve" => {
            let bundle: GroupTransferBundle = serde_json::from_str(json)?;
            validate_destination(&bundle, sessions, state).await?;
            // Validate the whole group before touching any lease. A retry of
            // the same reservation is harmless, but never fence a local owner.
            for session in &bundle.sessions {
                match read_transfer_lease(&session.session_id)? {
                    Some(lease)
                        if lease.away_host.as_deref() == Some(INBOUND_HOST)
                            && lease.epoch == session.epoch => {}
                    Some(lease) => ensure!(
                        !lease.is_here() && lease.epoch < session.epoch,
                        "destination session already owned or newer: {}",
                        session.session_id
                    ),
                    None => ensure!(
                        !crate::session::session_exists(&session.session_id),
                        "destination session already exists without a migration lease: {}",
                        session.session_id
                    ),
                }
            }
            for session in &bundle.sessions {
                let mut lease = transfer_lease(session, Some(INBOUND_HOST.into()));
                if let Some(previous) = read_transfer_lease(&session.session_id)? {
                    lease.repo_root = previous.repo_root;
                    lease.last_sync_snapshot = previous.last_sync_snapshot;
                    lease.last_sync_head = previous.last_sync_head;
                }
                storage::write_session_lease(&lease)?;
            }
            Ok(Some("{\"reserved\":true}".into()))
        }
        _ => bail!("unknown group_transfer action: {action}"),
    }
}

/// A client-side turn-complete event can precede release of the daemon's turn
/// reservation or its detached callbacks. Host preparation does not establish
/// daemon quiescence either. Briefly tolerate that drain race, but acquire the
/// same atomic fence on every attempt and never ignore genuinely busy work.
/// Recovery operations retain their immediate admission behavior.
/// Long enough to drain in-flight requests, callbacks and turn teardown across
/// every connected client. Must stay below the CLI RPC timeout.
const ADMISSION_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

fn admission_drain_timeout() -> std::time::Duration {
    if cfg!(test) {
        std::time::Duration::from_secs(2)
    } else {
        ADMISSION_DRAIN_TIMEOUT
    }
}

pub(super) async fn admit_transfer(
    gate: &crate::runtime_activity::ActivityGate,
    sessions: &BTreeSet<String>,
    action: &str,
    drain_timeout: std::time::Duration,
) -> Option<crate::runtime_activity::SessionIdleReservation> {
    let deadline = tokio::time::Instant::now() + drain_timeout;
    loop {
        // Register for release notifications before checking, so a release
        // between the check and the wait is never lost. The short poll is a
        // backstop for runtime-lock releases, which do not notify.
        let changed = gate.changed();
        tokio::pin!(changed);
        if let Some(idle) = gate.try_idle_sessions(sessions) {
            return Some(idle);
        }
        if !matches!(action, "inspect" | "prepare") || tokio::time::Instant::now() >= deadline {
            return None;
        }
        let poll =
            deadline.min(tokio::time::Instant::now() + std::time::Duration::from_millis(100));
        tokio::select! {
            _ = &mut changed => {}
            _ = tokio::time::sleep_until(poll) => {}
        }
    }
}
