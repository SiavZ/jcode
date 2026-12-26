// Purpose: Reserve the requested session and choose live attachment, live-only rejection or cold restore.
// Invariants: Recheck under the reservation, preserve distinct viewers and send todos before history for an existing owner.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/subscribe_working_dir.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/concurrency.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// └── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
use super::*;
use crate::server::state::send_event_to_targets;

use crate::server::client_state::{
    handle_get_history, send_resume_todos, spawn_model_prefetch_update,
};

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn handle_resume_session(
    id: u64,
    session_id: String,
    require_live: bool,
    working_dir_override: Option<&str>,
    client_instance_id: Option<&str>,
    client_has_local_history: bool,
    history_base: Option<crate::protocol::HistoryBase>,
    allow_session_takeover: bool,
    client_selfdev: &mut bool,
    client_session_id: &mut String,
    client_connection_id: &str,
    agent: &Arc<Mutex<Agent>>,
    provider: &Arc<dyn Provider>,
    registry: &mut Registry,
    sessions: &SessionAgents,
    shutdown_signals: &Arc<RwLock<HashMap<String, InterruptSignal>>>,
    soft_interrupt_queues: &SessionInterruptQueues,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    file_touch: &FileTouchService,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    client_count: &Arc<RwLock<usize>>,
    writer: &Arc<Mutex<WriteHalf>>,
    server_name: &str,
    server_icon: &str,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    supports_pdf_panels: bool,
    supports_turn_identity: bool,
) -> Result<Arc<Mutex<Agent>>> {
    let resume_start = Instant::now();
    // Subscribe to a target and ResumeSession both attach here. A T3 client
    // re-records its thread with SetSessionEnv right after; any other client
    // means T3 no longer drives the session.
    crate::session_env::record_t3_host_env(&session_id, &HashMap::new());
    let incoming_client_instance_id = client_instance_id.map(str::to_string);
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "resume_start".to_string()),
            ("request_id", id.to_string()),
            ("source_session_id", client_session_id.clone()),
            ("target_session_id", session_id.clone()),
            ("client_connection_id", client_connection_id.to_string()),
            (
                "client_instance_id",
                incoming_client_instance_id
                    .clone()
                    .unwrap_or_else(|| "none".to_string()),
            ),
            (
                "client_has_local_history",
                client_has_local_history.to_string(),
            ),
            ("allow_takeover", allow_session_takeover.to_string()),
        ],
    );
    // Serialize the check as well as restoration: a waiter must re-check the
    // published target instead of restoring a second runtime into its source.
    // Never hold a sessions/connections/agent guard while acquiring this gate.
    // A client that comes back at once waits for its old runtime to go.
    let resume_guard = if require_live {
        sessions.reserve(&session_id).await
    } else {
        sessions.reserve_vacant(&session_id).await
    };
    // Migration may replace the transcript on disk, but not runtime ownership.
    // Refresh the canonical idle owner in place instead of restoring a second
    // Agent into this connection's temporary placeholder.
    resume_guard.refresh_stale(working_dir_override).await?;
    let live_target_agent = claim_live_target_agent(
        &session_id,
        client_connection_id,
        incoming_client_instance_id.as_deref(),
        agent,
        sessions,
        client_connections,
    )
    .await;

    // The target can disappear after cwd resolution. Only the claim under
    // the connection lock authorizes a live-only attach, never a saved file.
    if require_live && live_target_agent.is_none() {
        drop(resume_guard);
        crate::server::client_writer::write_direct_event(
            writer,
            &ServerEvent::Error {
                id,
                message: not_live_message(&session_id),
                retry_after_secs: None,
                server_resumes: false,
            },
        )
        .await?;
        return Ok(Arc::clone(agent));
    }

    if let Some((live_target_agent, target_registry)) = live_target_agent {
        let live_target_agent = &live_target_agent;
        *registry = target_registry;
        drop(resume_guard);
        let old_session_id = client_session_id.clone();

        let conflicting_live_client = {
            let connections = client_connections.read().await;
            connections
                .values()
                .find(|info| {
                    info.client_id != client_connection_id && info.session_id == session_id
                })
                .cloned()
        };
        let live_target_busy = live_target_agent.try_lock().is_err();
        crate::logging::info(&format!(
            "Resume attach to existing live session {} from temporary {} on connection {}: live_target_busy={}, conflict_owner={}, conflict_processing={}, allow_takeover={}, local_history={}, incoming_instance={:?}",
            session_id,
            old_session_id,
            client_connection_id,
            live_target_busy,
            conflicting_live_client
                .as_ref()
                .map(|info| info.client_id.as_str())
                .unwrap_or("<none>"),
            conflicting_live_client
                .as_ref()
                .map(|info| info.is_processing)
                .unwrap_or(false),
            allow_session_takeover,
            client_has_local_history,
            incoming_client_instance_id
        ));

        if old_session_id != session_id {
            cleanup_detached_source_session_if_unused(
                &old_session_id,
                client_connection_id,
                agent,
                sessions,
                shutdown_signals,
                soft_interrupt_queues,
                client_connections,
                swarm_members,
                swarms_by_id,
                file_touch,
                channel_subscriptions,
                channel_subscriptions_by_session,
                swarm_plans,
                swarm_coordinators,
            )
            .await;
        }

        if let Some(conflict) = conflicting_live_client {
            let incoming_instance_id = incoming_client_instance_id.as_deref();
            let existing_instance_id = conflict.client_instance_id.as_deref();
            let distinct_client_instances = incoming_instance_id
                .zip(existing_instance_id)
                .map(|(incoming, existing)| incoming != existing)
                .unwrap_or(false);
            let can_take_over_live_session =
                allow_session_takeover && client_has_local_history && !distinct_client_instances;

            if can_take_over_live_session {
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
                if transferred_processing {
                    crate::logging::warn(&format!(
                        "Taking over live session {} from {} while old owner reports processing; new connection receives status/tool metadata but not the old processing task handle",
                        session_id, conflict.client_id
                    ));
                } else {
                    crate::logging::info(&format!(
                        "Taking over live session {} from idle owner {}",
                        session_id, conflict.client_id
                    ));
                }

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
            }
        }

        register_session_event_sender(
            swarm_members,
            &session_id,
            client_connection_id,
            client_event_tx.clone(),
        )
        .await;

        let is_canary = match live_target_agent.try_lock() {
            Ok(guard) => guard.is_canary(),
            Err(_) => crate::server::run_blocking_io(|| {
                crate::session::Session::load_startup_stub(&session_id)
            })
            .map(|session| session.is_canary)
            .unwrap_or_else(|error| {
                crate::logging::warn(&format!(
                    "Failed to load canary session fallback for {session_id}: {error}"
                ));
                false
            }),
        };
        if is_canary {
            *client_selfdev = true;
            registry.register_selfdev_tools().await;
        }

        if *client_session_id != session_id {
            // Release callbacks before acknowledging the switch, so another
            // attached client cannot send the old session's call to this one.
            drop(crate::tool::sdk::ConnectionGuard(
                client_connection_id.to_string(),
            ));
        }
        *client_session_id = session_id.clone();

        send_resume_todos(&session_id, writer).await?;
        handle_get_history(
            id,
            &session_id,
            false,
            live_target_agent,
            provider,
            sessions,
            client_connections,
            client_count,
            writer,
            server_name,
            server_icon,
            None,
            supports_pdf_panels,
            supports_turn_identity,
            history_base,
        )
        .await?;
        send_event_to_targets([client_event_tx], ServerEvent::Done { id });
        if let Some(wait) = crate::server::usage_limit_resume::running_wait(&session_id) {
            // The limit was reported before this client came.
            let left = wait.resume_at - chrono::Utc::now();
            let limit = ServerEvent::Error {
                id: 0,
                message: format!("The turn waits for a {} to end.", wait.kind.label()),
                retry_after_secs: Some(left.num_seconds().max(0) as u64),
                server_resumes: true,
            };
            let observer = sessions.turn_observer(&session_id);
            let turn = observer.and_then(|observer| observer.snapshot().1);
            let event = match turn.filter(|_| supports_turn_identity) {
                Some(identity) => ServerEvent::TurnEvent {
                    identity,
                    usage_recovery: Some(crate::usage::usage_recovery_cursor()),
                    event: Box::new(limit),
                },
                None => limit,
            };
            send_event_to_targets([client_event_tx], event);
        }
        // A completion that found the agent locked by the history send above
        // is queued with no turn left to drain it.
        crate::server::live_turn::run_stranded_background_completions(
            session_id.clone(),
            Arc::clone(live_target_agent),
            crate::server::live_turn::LiveTurnSwarmContext::new(
                swarm_members,
                swarms_by_id,
                event_history,
                event_counter,
                swarm_event_tx,
            ),
        )
        .await;
        rebind_mcp_dir(
            registry,
            live_target_agent,
            working_dir_override,
            client_event_tx,
            mcp_pool,
            &session_id,
        )
        .await;
        spawn_model_prefetch_update(Arc::clone(provider), Arc::clone(live_target_agent));
        crate::logging::event_info(
            "SESSION_LIFECYCLE",
            vec![
                ("phase", "resume_live_attach_done".to_string()),
                ("request_id", id.to_string()),
                ("old_session_id", old_session_id),
                ("target_session_id", session_id.clone()),
                ("client_connection_id", client_connection_id.to_string()),
                ("live_target_busy", live_target_busy.to_string()),
                ("elapsed_ms", resume_start.elapsed().as_millis().to_string()),
            ],
        );
        return Ok(Arc::clone(live_target_agent));
    }

    if !attachment::can_restore_session(
        id,
        &session_id,
        client_connection_id,
        incoming_client_instance_id.as_deref(),
        allow_session_takeover,
        client_has_local_history,
        client_connections,
        client_debug_state,
        client_event_tx,
        resume_start,
    )
    .await
    {
        return Ok(Arc::clone(agent));
    }

    restore::restore_session(
        id,
        session_id,
        working_dir_override,
        history_base,
        client_selfdev,
        client_session_id,
        client_connection_id,
        agent,
        provider,
        registry,
        sessions,
        shutdown_signals,
        soft_interrupt_queues,
        client_connections,
        swarm_members,
        swarms_by_id,
        file_touch,
        channel_subscriptions,
        channel_subscriptions_by_session,
        swarm_plans,
        swarm_coordinators,
        client_count,
        writer,
        server_name,
        server_icon,
        client_event_tx,
        mcp_pool,
        event_history,
        event_counter,
        swarm_event_tx,
        supports_pdf_panels,
        supports_turn_identity,
        incoming_client_instance_id,
        resume_guard,
        resume_start,
    )
    .await
}
