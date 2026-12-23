// Purpose: Check destination ownership and install transferred plans, members and hook identities.
// Invariants: Reject live or unrelated destination members. Verify transcript epochs before installing any swarm.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/group_transfer/commands.rs
// ├── crates/jcode-app-core/src/server/group_transfer_hook_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// └── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
use super::*;

pub(super) async fn validate_destination(
    bundle: &GroupTransferBundle,
    sessions: &SessionAgents,
    state: &SwarmState,
) -> Result<()> {
    validate_bundle(bundle)?;
    let ids: HashSet<_> = bundle
        .sessions
        .iter()
        .map(|s| s.session_id.as_str())
        .collect();
    // Refuse to replace a live destination copy, including an idle one.
    ensure!(
        sessions
            .read()
            .await
            .keys()
            .all(|id| !ids.contains(id.as_str())),
        "destination has a live session with a transferred id"
    );
    let existing = snapshots(state).await;
    for other in &existing {
        if !swarm_session_ids(other)
            .iter()
            .all(|id| !ids.contains(id.as_str()))
        {
            ensure!(
                bundle.swarms.iter().any(|s| s.swarm_id == other.swarm_id),
                "transferred session belongs to another destination swarm"
            );
        }
    }
    for swarm in &bundle.swarms {
        if let Some(durable) = swarm_persistence::read_transfer_snapshot(&swarm.swarm_id)? {
            ensure!(
                swarm_session_ids(&durable)
                    .iter()
                    .all(|id| ids.contains(id.as_str())),
                "destination durable swarm contains unrelated sessions: {}",
                swarm.swarm_id
            );
        }
        if let Some(other) = existing.iter().find(|s| s.swarm_id == swarm.swarm_id) {
            ensure!(
                swarm_session_ids(other)
                    .iter()
                    .all(|id| ids.contains(id.as_str())),
                "destination swarm contains unrelated sessions: {}",
                swarm.swarm_id
            );
        }
    }
    Ok(())
}

pub(super) async fn import_bundle(
    bundle: &GroupTransferBundle,
    sessions: &SessionAgents,
    state: &SwarmState,
) -> Result<()> {
    validate_destination(bundle, sessions, state).await?;
    let mut destination_dirs = std::collections::HashMap::new();
    for transfer in &bundle.sessions {
        let session =
            crate::server::run_blocking_io(|| crate::session::Session::load(&transfer.session_id))?;
        ensure!(
            session.migration_epoch == transfer.epoch,
            "destination session/lease epoch mismatch: {}",
            transfer.session_id
        );
        verify_source_fence(transfer, INBOUND_HOST)?;
        destination_dirs.insert(
            transfer.session_id.clone(),
            session.working_dir.map(std::path::PathBuf::from),
        );
    }
    let mut guards = Vec::new();
    let mut swarms = bundle.swarms.clone();
    for swarm in &mut swarms {
        for member in &mut swarm.members {
            // Session installation owns repository path remapping. Never
            // retain the source machine's checkout path in runtime metadata.
            if let Some(directory) = destination_dirs.get(&member.record.session_id) {
                member.record.working_dir = directory.clone();
            }
        }
    }
    swarms.sort_by(|a, b| a.swarm_id.cmp(&b.swarm_id));
    for swarm in &swarms {
        guards.push(
            super::super::swarm_operation_lock(&swarm.swarm_id)
                .lock_owned()
                .await,
        );
    }
    validate_destination(bundle, sessions, state).await?;
    // Validate all runtime projections before writing snapshots or mutating
    // live maps, so a malformed member cannot partially install a group.
    let restored_members = swarms
        .iter()
        .map(|swarm| {
            swarm
                .members
                .iter()
                .map(|member| {
                    swarm_persistence::from_persisted_member(
                        member.clone(),
                        swarm.updated_at_unix_ms,
                        swarm.updated_at_unix_ms,
                        std::time::Duration::MAX,
                    )
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Transferred member {} unexpectedly expired in swarm {}",
                            member.record.session_id,
                            swarm.swarm_id
                        )
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    // Worker hook identities travel with the bundle. They are registered only
    // once the import is installed, and never fire a start event.
    let hook_identities: Vec<(String, crate::hooks::SwarmIdentity)> = swarms
        .iter()
        .flat_map(|swarm| swarm.members.iter())
        .filter_map(|member| {
            member
                .hook_identity
                .clone()
                .map(|identity| (member.record.session_id.clone(), identity))
        })
        .collect();
    // Durable writes happen before installation. No unrelated snapshot is read,
    // rewritten or pruned via the startup loader.
    for swarm in &swarms {
        swarm_persistence::write_transfer_snapshot(swarm)?;
    }
    // Deliberately leave inbound leases in place. The transport journals a
    // durable successful import before activating selected members. Retrying
    // this operation while still pending never starts a conversation turn.
    let mut members = state.members.write().await;
    let mut by_id = state.swarms_by_id.write().await;
    let mut plans = state.plans.write().await;
    let mut coordinators = state.coordinators.write().await;
    for (swarm, restored_members) in swarms.into_iter().zip(restored_members) {
        members.retain(|_, member| member.swarm_id.as_deref() != Some(&swarm.swarm_id));
        let mut member_ids = HashSet::new();
        for member in restored_members {
            member_ids.insert(member.session_id.clone());
            members.insert(member.session_id.clone(), member);
        }
        by_id.insert(swarm.swarm_id.clone(), member_ids);
        plans.remove(&swarm.swarm_id);
        if let Some(plan) = swarm.plan {
            plans.insert(
                swarm.swarm_id.clone(),
                swarm_persistence::from_persisted_plan(plan, swarm.updated_at_unix_ms),
            );
        }
        coordinators.remove(&swarm.swarm_id);
        if let Some(coordinator) = swarm.coordinator_session_id {
            coordinators.insert(swarm.swarm_id, coordinator);
        }
    }
    for (session_id, identity) in hook_identities {
        crate::hooks::register_swarm_identity(&session_id, identity);
    }
    Ok(())
}
