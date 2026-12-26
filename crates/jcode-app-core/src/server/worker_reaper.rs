// Purpose: Close idle spawned workers and clear their agent, membership and channel registrations.
// Invariants: Recheck eligibility before removal and retain hook identity through final agent shutdown.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/worker_reaper.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/departure.rs
// ├── crates/jcode-app-core/src/server/swarm/retention.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/worker_reaper.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/maintenance.rs
use super::*;

/// Reap spawned swarm workers that finished their work and have sat idle past
/// the reap window: ask any attached client window to close, shut down the
/// server-side agent, and remove the member from swarm state.
///
/// This is the server-side backstop for coordinator `cleanup`: coordinators
/// that get interrupted, replaced, or never call cleanup used to leave every
/// spawned worker running forever (one ~80-150 MB client process each). Only
/// agent-spawned members (`report_back_to_session_id` set) are eligible;
/// user-created sessions are never touched. See
/// [`swarm::idle_spawned_worker_reap_candidates`] for the exact policy.
pub(super) async fn reap_idle_spawned_workers(
    sessions: &SessionAgents,
    swarm_state: &SwarmState,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    soft_interrupt_queues: &SessionInterruptQueues,
) -> usize {
    let Some(idle_after) = swarm::swarm_idle_worker_reap_after() else {
        return 0;
    };
    let candidates = {
        let members = swarm_state.members.read().await;
        swarm::idle_spawned_worker_reap_candidates(&members, idle_after)
    };
    if candidates.is_empty() {
        return 0;
    }

    let mut reaped = 0usize;
    for session_id in candidates {
        // Re-validate under the current map: status may have changed between
        // candidate collection and removal (a resumed/reassigned worker).
        let queue = soft_interrupt_queues.read().await.get(&session_id).cloned();
        let still_reapable = {
            let members = swarm_state.members.read().await;
            members.get(&session_id).is_some_and(|member| {
                member.report_back_to_session_id.is_some()
                    && member.role != "coordinator"
                    && (member.status == "ready"
                        || swarm::member_status_is_terminal(&member.status))
                    && member.last_status_change.elapsed() >= idle_after
                    // Not idle: its input runs once the disk takes it.
                    && !queue
                        .as_ref()
                        .is_some_and(|queue| live_turn::queued_turn_waits(member, queue))
            })
        };
        if !still_reapable {
            continue;
        }

        // Ask any attached client (visible spawned window) to close itself.
        let notified = fanout_session_event(
            &swarm_state.members,
            &session_id,
            ServerEvent::SessionCloseRequested {
                reason: format!(
                    "Idle spawned worker reaped after {}s of inactivity",
                    idle_after.as_secs()
                ),
            },
        )
        .await;

        if notified == 0 {
            crate::logging::debug("Idle worker has no attached client to notify");
        }

        if let Some(agent_arc) = remove_session_entry(sessions, &session_id).await {
            remove_session_interrupt_queue(soft_interrupt_queues, &session_id).await;
            remove_background_tool_signal(&session_id);
            if let Ok(mut agent) = agent_arc.try_lock() {
                agent.mark_closed();
                crate::hooks::forget_swarm_identity(&session_id);
            } else {
                let session_id = session_id.clone();
                let closing = Arc::clone(&agent_arc);
                tokio::spawn(async move {
                    let mut agent = closing.lock().await;
                    if agent.session_id() == session_id {
                        agent.mark_closed();
                    }
                    crate::hooks::forget_swarm_identity(&session_id);
                });
            }
        } else {
            crate::hooks::forget_swarm_identity(&session_id);
        }

        let removed_swarm_id = {
            let mut members = swarm_state.members.write().await;
            members
                .remove(&session_id)
                .and_then(|member| member.swarm_id)
        };
        if let Some(ref swarm_id) = removed_swarm_id {
            remove_session_from_swarm(
                &session_id,
                swarm_id,
                &swarm_state.members,
                &swarm_state.swarms_by_id,
                &swarm_state.coordinators,
                &swarm_state.plans,
            )
            .await;
        }
        remove_session_channel_subscriptions(
            &session_id,
            channel_subscriptions,
            channel_subscriptions_by_session,
        )
        .await;
        crate::logging::info(&format!(
            "Reaped idle spawned swarm worker {session_id} (idle > {}s)",
            idle_after.as_secs()
        ));
        reaped += 1;
    }
    reaped
}
