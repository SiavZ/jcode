// Purpose: Coordinate session environment updates, headless recovery and terminal member cleanup.
// Invariants: Recheck liveness before collection and serialize persisted writes per swarm.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/maintenance.rs
use super::*;
pub(super) use crate::tool::selfdev::ReloadContext;

pub(super) fn idle_monitor_should_start(
    client_count: usize,
    has_live_headless_worker: bool,
) -> bool {
    client_count == 0 && !has_live_headless_worker
}

pub(super) async fn has_live_headless_worker(
    sessions: &SessionAgents,
    swarm_state: &SwarmState,
) -> bool {
    let live_sessions: HashSet<String> = sessions.read().await.keys().cloned().collect();
    swarm_state
        .members
        .read()
        .await
        .values()
        .any(|member| member.is_headless && live_sessions.contains(&member.session_id))
}

/// Keep session presence locked until the synchronous registry update finishes.
/// Otherwise a stale attached client could recreate credentials after teardown.
pub(crate) async fn set_live_session_env(
    sessions: &SessionAgents,
    session_id: &str,
    env: HashMap<String, String>,
) -> anyhow::Result<()> {
    let sessions = sessions.read().await;
    if !sessions.contains_key(session_id) {
        anyhow::bail!("Session is no longer active");
    }
    crate::session_env::set_session_env(session_id, env.clone())?;
    crate::session_env::record_t3_host_env(session_id, &env);
    Ok(())
}

const SWARM_TERMINAL_MEMBER_GC_BATCH_SIZE: usize = 64;

pub(super) async fn prune_expired_terminal_swarm_members(
    sessions: &SessionAgents,
    swarm_state: &SwarmState,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
) -> usize {
    let retention = swarm::swarm_terminal_member_retention();
    let mut candidates = {
        let members = swarm_state.members.read().await;
        expired_terminal_member_ids(&members, retention)
    };
    candidates.truncate(SWARM_TERMINAL_MEMBER_GC_BATCH_SIZE);
    if candidates.is_empty() {
        return 0;
    }

    let live_sessions: HashSet<String> = sessions.read().await.keys().cloned().collect();
    let mut pruned = 0usize;
    for session_id in candidates {
        // A session can be resumed between candidate collection and removal.
        // Never collect a member that currently has a live agent runtime.
        if live_sessions.contains(&session_id) || sessions.read().await.contains_key(&session_id) {
            continue;
        }
        let removed_swarm_id = {
            let mut members = swarm_state.members.write().await;
            let still_expired = members.get(&session_id).is_some_and(|member| {
                swarm::member_status_is_terminal(&member.status)
                    && member.last_status_change.elapsed() >= retention
            });
            if still_expired {
                members
                    .remove(&session_id)
                    .and_then(|member| member.swarm_id)
            } else {
                None
            }
        };
        let Some(swarm_id) = removed_swarm_id else {
            continue;
        };
        crate::hooks::forget_swarm_identity(&session_id);

        remove_session_from_swarm(
            &session_id,
            &swarm_id,
            &swarm_state.members,
            &swarm_state.swarms_by_id,
            &swarm_state.coordinators,
            &swarm_state.plans,
        )
        .await;
        remove_session_channel_subscriptions(
            &session_id,
            channel_subscriptions,
            channel_subscriptions_by_session,
        )
        .await;
        pruned += 1;
    }

    if pruned > 0 {
        crate::logging::info(&format!(
            "Garbage-collected {pruned} expired terminal swarm member(s)"
        ));
    }
    pruned
}

pub(crate) async fn persist_swarm_state_for(swarm_id: &str, swarm_state: &SwarmState) {
    // Never call this while holding any SwarmState map guard. The operation
    // lock deliberately spans the independent map reads and atomic file write.
    let operation_lock = swarm_operation_lock(swarm_id);
    let _operation_guard = operation_lock.lock().await;
    let runtime = swarm_state.load_runtime(swarm_id).await;
    persist_swarm_state_snapshot(
        swarm_id,
        runtime.plan.as_ref(),
        runtime.coordinator_session_id.as_deref(),
        &runtime.members,
    );
}

#[cfg(test)]
pub(crate) async fn remove_persisted_swarm_state_for(swarm_id: &str, swarm_state: &SwarmState) {
    // Persist and remove share one per-swarm ordering domain. The file version
    // is an extra CAS guard against direct/recovery writers outside this path.
    let operation_lock = swarm_operation_lock(swarm_id);
    let _operation_guard = operation_lock.lock().await;
    let file_version = capture_swarm_state_version(swarm_id);
    let runtime = swarm_state.load_runtime(swarm_id).await;
    if runtime.has_any_state() {
        return;
    }
    let _ = remove_swarm_state_if_version(swarm_id, &file_version);
}

pub(super) fn headless_member_should_restore(status: &str, is_headless: bool) -> bool {
    is_headless
        && !matches!(
            status,
            "ready" | "completed" | "done" | "failed" | "stopped" | "suspended" | "paused"
        )
}

pub(super) fn headless_reload_continuation_message(
    reload_ctx: Option<ReloadContext>,
) -> Option<String> {
    ReloadContext::recovery_directive(reload_ctx.as_ref(), true, "", None)
        .map(|directive| directive.continuation_message)
}
