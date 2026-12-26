// Purpose: Claim live targets, retire unclaimed source runtimes and arbitrate conflicting owners before restore.
// Invariants: Lock connections before sessions, verify source identity and transfer processing metadata only on authorized takeover.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// └── crates/jcode-app-core/src/server/client_session_tests.rs
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn cleanup_detached_source_session_if_unused(
    old_session_id: &str,
    client_connection_id: &str,
    source_agent: &Arc<Mutex<Agent>>,
    sessions: &SessionAgents,
    shutdown_signals: &Arc<RwLock<HashMap<String, InterruptSignal>>>,
    soft_interrupt_queues: &SessionInterruptQueues,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    file_touch: &FileTouchService,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
) {
    unregister_session_event_sender(swarm_members, old_session_id, client_connection_id).await;

    if !remove_detached_source_if_unclaimed(
        old_session_id,
        client_connection_id,
        source_agent,
        sessions,
        client_connections,
    )
    .await
    {
        return;
    }

    {
        let mut agent_guard = source_agent.lock().await;
        agent_guard.mark_closed();
    }

    {
        let mut signals = shutdown_signals.write().await;
        signals.remove(old_session_id);
    }
    remove_background_tool_signal(old_session_id);
    remove_session_interrupt_queue(soft_interrupt_queues, old_session_id).await;
    remove_session_channel_subscriptions(
        old_session_id,
        channel_subscriptions,
        channel_subscriptions_by_session,
    )
    .await;
    file_touch.clear_session(old_session_id).await;

    let removed_swarm_id = {
        let mut members = swarm_members.write().await;
        members
            .remove(old_session_id)
            .and_then(|member| member.swarm_id)
    };
    if let Some(swarm_id) = removed_swarm_id {
        remove_session_from_swarm(
            old_session_id,
            &swarm_id,
            swarm_members,
            swarms_by_id,
            swarm_coordinators,
            swarm_plans,
        )
        .await;
    }
}

/// Removes a detached source only while holding the same connection-registry
/// write lock used to claim a live resume target. The connection registry is
/// the attachment authority, so the lock order for transitions is always
/// `client_connections` then `sessions`.
pub(super) async fn remove_detached_source_if_unclaimed(
    old_session_id: &str,
    client_connection_id: &str,
    source_agent: &Arc<Mutex<Agent>>,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
) -> bool {
    let connections = client_connections.write().await;
    if connections
        .values()
        .any(|info| info.client_id != client_connection_id && info.session_id == old_session_id)
    {
        return false;
    }

    let owns_source = sessions.remove_if_same(old_session_id, source_agent).await;
    if owns_source {
        crate::session_env::remove_session_env(old_session_id);
    }
    owns_source
}

/// Atomically reserves an existing live target for this connection.
///
/// Reserving under the connection write lock prevents another connection's
/// detached-source cleanup from observing no users after we have selected the
/// target but before our connection record is updated.
pub(super) async fn claim_live_target_agent(
    session_id: &str,
    client_connection_id: &str,
    client_instance_id: Option<&str>,
    _source_agent: &Arc<Mutex<Agent>>,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
) -> Option<(Arc<Mutex<Agent>>, Registry)> {
    let mut connections = client_connections.write().await;
    let sessions_guard = sessions.read().await;
    let target = sessions_guard.get(session_id).cloned()?;
    let registry = sessions.tool_registry(session_id)?;
    let info = connections.get_mut(client_connection_id)?;
    crate::session::clear_window_closed(session_id);
    info.session_id = session_id.to_string();
    info.client_instance_id = client_instance_id.map(str::to_string);
    info.last_seen = Instant::now();
    Some((target, registry))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn can_restore_session(
    id: u64,
    session_id: &str,
    client_connection_id: &str,
    incoming_client_instance_id: Option<&str>,
    allow_session_takeover: bool,
    client_has_local_history: bool,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
    writer: &Arc<Mutex<WriteHalf>>,
    resume_start: Instant,
) -> Result<bool> {
    let conflicting_live_client = {
        let connections = client_connections.read().await;
        connections
            .values()
            .find(|info| info.client_id != client_connection_id && info.session_id == session_id)
            .cloned()
    };

    if let Some(conflict) = conflicting_live_client {
        let incoming_instance_id = incoming_client_instance_id;
        let existing_instance_id = conflict.client_instance_id.as_deref();
        let same_client_instance = incoming_instance_id
            .zip(existing_instance_id)
            .map(|(incoming, existing)| incoming == existing)
            .unwrap_or(false);
        let distinct_client_instances = incoming_instance_id
            .zip(existing_instance_id)
            .map(|(incoming, existing)| incoming != existing)
            .unwrap_or(false);
        let can_take_over_live_session = allow_session_takeover
            && (same_client_instance || (client_has_local_history && !distinct_client_instances));

        crate::logging::info(&format!(
            "Resume attach decision for session {} on connection {}: allow_takeover={}, local_history={}, same_client_instance={}, distinct_client_instances={}, incoming_instance={:?}, existing_instance={:?}, existing_owner={}",
            session_id,
            client_connection_id,
            allow_session_takeover,
            client_has_local_history,
            same_client_instance,
            distinct_client_instances,
            incoming_client_instance_id,
            conflict.client_instance_id,
            conflict.client_id,
        ));

        if can_take_over_live_session {
            crate::logging::info(&format!(
                "Taking over live session {} on connection {} by superseding {}",
                session_id, client_connection_id, conflict.client_id
            ));

            let (disconnect_tx, debug_client_id, transferred_processing, transferred_tool_name) = {
                let mut connections = client_connections.write().await;
                let removed = connections.remove(&conflict.client_id);
                if let Some(info) = removed {
                    (
                        Some(info.disconnect_tx),
                        info.debug_client_id,
                        info.is_processing,
                        info.current_tool_name,
                    )
                } else {
                    (
                        None,
                        conflict.debug_client_id,
                        conflict.is_processing,
                        conflict.current_tool_name,
                    )
                }
            };

            {
                let mut connections = client_connections.write().await;
                if let Some(info) = connections.get_mut(client_connection_id) {
                    info.is_processing = transferred_processing;
                    info.current_tool_name = transferred_tool_name;
                }
            }

            if let Some(debug_client_id) = debug_client_id.as_deref() {
                let mut debug_state = client_debug_state.write().await;
                debug_state.unregister(debug_client_id);
            }

            if let Some(disconnect_tx) = disconnect_tx
                && let Err(error) = disconnect_tx.send(())
            {
                crate::logging::debug(&format!(
                    "Previous session client already disconnected: {error}"
                ));
            }
        } else {
            if allow_session_takeover && distinct_client_instances {
                crate::logging::warn(&format!(
                    "Rejecting reconnect takeover for session {} on connection {} because the incoming client is a different live instance from the current owner; incoming_instance={:?}, existing_instance={:?}, existing live owner is {}",
                    session_id,
                    client_connection_id,
                    incoming_client_instance_id,
                    conflict.client_instance_id,
                    conflict.client_id
                ));
            } else if allow_session_takeover && !client_has_local_history && !same_client_instance {
                crate::logging::warn(&format!(
                    "Rejecting reconnect takeover for session {} on connection {} because the incoming client does not match the existing owner instance and has no local history; incoming_instance={:?}, existing_instance={:?}, existing live owner is {}",
                    session_id,
                    client_connection_id,
                    incoming_client_instance_id,
                    conflict.client_instance_id,
                    conflict.client_id
                ));
            } else {
                crate::logging::warn(&format!(
                    "Rejecting duplicate live attach for session {} on connection {} because {} is already attached",
                    session_id, client_connection_id, conflict.client_id
                ));
            }
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "resume_rejected".to_string()),
                    ("request_id", id.to_string()),
                    ("target_session_id", session_id.to_string()),
                    ("client_connection_id", client_connection_id.to_string()),
                    ("conflict_client_id", conflict.client_id),
                    ("elapsed_ms", resume_start.elapsed().as_millis().to_string()),
                ],
            );
            // Not queued: a refused subscribe ends its connection.
            crate::server::client_writer::write_direct_event(
                writer,
                &ServerEvent::Error {
                    id,
                    message: format!(
                        "Session '{}' is already live but could not be shared safely with this connection.",
                        session_id
                    ),
                    retry_after_secs: Some(1),
                    server_resumes: false,
                },
            )
            .await?;
            return Ok(false);
        }
    }

    Ok(true)
}
