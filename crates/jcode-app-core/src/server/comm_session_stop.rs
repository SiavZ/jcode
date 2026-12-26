// Purpose: Validate ownership, cancel the target and remove its runtime membership while recording an explicit stop.
// Invariants: Claim the terminal hook transition once and preserve final session state through cleanup.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/session_options.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_stop_target.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory_agent.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_session_stop.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_explicit_stop.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// └── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
//! Stop owned swarm workers after atomically claiming their final hook transition.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn handle_comm_stop(
    id: u64,
    req_session_id: String,
    target_session: String,
    force: bool,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    soft_interrupt_queues: &SessionInterruptQueues,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    // Stopping is authorized per-target by ownership (the requester is the
    // target's spawner or a transitive ancestor) rather than by the swarm-level
    // coordinator slot, so that any parent can stop agents in its own subtree.
    // We only require the requester to be a member of a swarm here; the concrete
    // permission check happens below via `stop_allowed`.
    let swarm_id = {
        let members = swarm_members.read().await;
        members
            .get(&req_session_id)
            .and_then(|member| member.swarm_id.clone())
    };
    let Some(swarm_id) = swarm_id else {
        if client_event_tx
            .send(ServerEvent::Error {
                id,
                message: "Not in a swarm.".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            })
            .is_err()
        {
            crate::logging::debug("Swarm stop response receiver disconnected");
        }
        return;
    };

    let target_session =
        match resolve_stop_target_session(&swarm_id, &target_session, swarm_members).await {
            Ok(target_session) => target_session,
            Err(message) => {
                if client_event_tx
                    .send(ServerEvent::Error {
                        id,
                        message,
                        retry_after_secs: None,
                        server_resumes: false,
                    })
                    .is_err()
                {
                    crate::logging::debug("Swarm stop response receiver disconnected");
                }
                return;
            }
        };

    let stop_allowed = {
        let members = swarm_members.read().await;
        members
            .get(&target_session)
            .map(|member| {
                swarm_stop_allowed_by_owner(&req_session_id, member, force)
                    || (!force
                        && crate::server::swarm_is_self_or_ancestor(
                            &members,
                            &req_session_id,
                            &target_session,
                        ))
            })
            .unwrap_or(false)
    };
    if !stop_allowed {
        if client_event_tx.send(ServerEvent::Error {
            id,
            message: format!(
                "Refusing to stop session '{target_session}' because it was not spawned by this coordinator. Pass force=true to stop a non-owned/user-created swarm session explicitly."
            ),
            retry_after_secs: None,
            server_resumes: false,
        }).is_err() { crate::logging::debug("Swarm stop response receiver disconnected"); }
        return;
    }

    let attached_clients = fanout_session_event(
        swarm_members,
        &target_session,
        ServerEvent::SessionCloseRequested {
            reason: format!("Stopped by coordinator {req_session_id}"),
        },
    )
    .await;
    if attached_clients == 0 {
        crate::logging::debug("Swarm stop target has no attached client to notify");
    }

    let mutation_key = request_key(&req_session_id, "stop", &[swarm_id, target_session.clone()]);
    let Some(mutation_state) = begin_or_replay(
        swarm_mutation_runtime,
        &mutation_key,
        "stop",
        &req_session_id,
        id,
        client_event_tx,
    )
    .await
    else {
        return;
    };

    // Capture the closing observer before lifecycle cleanup forgets its identity.
    // Stopping publishes no status update of its own.
    let stopping_transition = {
        // Claim the transition under the write lock: a concurrent completion
        // update then sees `stopped` rather than `running`, so the end hook
        // fires exactly once.
        let mut members = swarm_members.write().await;
        let coordinator_working_dir = members
            .get(&req_session_id)
            .and_then(|coordinator| coordinator.working_dir.as_ref())
            .map(|dir| dir.display().to_string());
        members.get_mut(&target_session).map(|member| {
            let old_status = std::mem::replace(&mut member.status, "stopped".to_string());
            let running_ms = member.last_status_change.elapsed().as_millis() as u64;
            member.last_status_change = std::time::Instant::now();
            (old_status, running_ms, coordinator_working_dir)
        })
    };
    if let Some((old_status, running_ms, coordinator_working_dir)) = stopping_transition {
        crate::server::swarm::swarm_hooks::member_status_changed(
            &crate::server::swarm::swarm_hooks::StatusTransition {
                session_id: &target_session,
                old_status: &old_status,
                new_status: "stopped",
                status_changed: true,
                duration_ms: running_ms,
                completion_report: None,
                coordinator_working_dir: coordinator_working_dir.as_deref(),
            },
        );
    }
    // Whoever opens the stopped worker later must not run its cut turn again.
    crate::server::end_closed_session(&target_session).await;
    // Cancel the worker's in-flight turn before its handles are removed, or it
    // keeps generating and editing files with nothing left to stop it by.
    crate::server::swarm::cancel_active_turns(&target_session);

    let removed_agent = crate::server::remove_session_entry(sessions, &target_session).await;
    let removed_live_agent = removed_agent.is_some();
    let mut deferred_identity_cleanup = false;
    if let Some(agent_arc) = removed_agent {
        crate::server::closed_session::end_loaded(&target_session, soft_interrupt_queues).await;
        remove_session_interrupt_queue(soft_interrupt_queues, &target_session).await;
        remove_background_tool_signal(&target_session);
        if let Ok(mut agent) = agent_arc.try_lock() {
            agent.mark_closed();
            let memory_enabled = agent.memory_enabled();
            let transcript = if memory_enabled {
                Some(agent.build_transcript_for_extraction())
            } else {
                None
            };
            let sid = target_session.clone();
            let working_dir = agent.working_dir().map(|dir| dir.to_string());
            drop(agent);
            if let Some(transcript) = transcript {
                crate::memory_agent::trigger_final_extraction_with_dir(
                    transcript,
                    sid,
                    working_dir,
                );
            }
        } else {
            // The agent was mid-turn so its lock was busy; still record that
            // the session is closed, or it looks alive on disk forever (and
            // reload keeps re-announcing awaits on it).
            if let Ok(mut session) =
                crate::server::run_blocking_io(|| crate::session::Session::load(&target_session))
            {
                session.mark_closed();
                // save_prepared: a worker stopped before it wrote any message
                // must still persist Closed (plain save skips empty sessions).
                if let Err(error) = session.save_prepared() {
                    crate::logging::warn(&format!(
                        "stop {target_session}: failed to persist closed status: {error}"
                    ));
                }
            }
            deferred_identity_cleanup = true;
            let stopped_session = target_session.clone();
            let stopped_agent = Arc::clone(&agent_arc);
            crate::runtime_activity::spawn(async move {
                let mut agent = stopped_agent.lock().await;
                if agent.session_id() == stopped_session {
                    agent.mark_closed();
                }
                crate::hooks::forget_swarm_identity(&stopped_session);
            });
        }
    }
    if !deferred_identity_cleanup {
        crate::hooks::forget_swarm_identity(&target_session);
    }

    let (removed_swarm_id, removed_name) = {
        let mut members = swarm_members.write().await;
        if let Some(member) = members.remove(&target_session) {
            if let Some(swarm) = &member.swarm_id {
                crate::server::swarm_mutation_state::record_explicit_stop(
                    swarm,
                    &target_session,
                    member.friendly_name.as_deref(),
                );
            }
            (member.swarm_id, member.friendly_name)
        } else {
            (None, None)
        }
    };
    if let Some(ref swarm_id) = removed_swarm_id {
        record_swarm_event(
            event_history,
            event_counter,
            swarm_event_tx,
            target_session.clone(),
            removed_name.clone(),
            Some(swarm_id.clone()),
            SwarmEventType::MemberChange {
                action: "left".to_string(),
            },
        )
        .await;
        remove_session_from_swarm(
            &target_session,
            swarm_id,
            swarm_members,
            swarms_by_id,
            swarm_coordinators,
            swarm_plans,
        )
        .await;
    }
    remove_session_channel_subscriptions(
        &target_session,
        channel_subscriptions,
        channel_subscriptions_by_session,
    )
    .await;

    let response = if removed_live_agent || removed_swarm_id.is_some() {
        PersistedSwarmMutationResponse::Done
    } else {
        PersistedSwarmMutationResponse::Error {
            message: format!("Unknown session '{target_session}'"),
            retry_after_secs: None,
        }
    };
    finish_request(swarm_mutation_runtime, &mutation_state, response).await;
}
