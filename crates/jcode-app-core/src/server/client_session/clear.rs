// Purpose: Create a fresh runtime with inherited model choice and reconnect the clearing client.
// Invariants: Claim both mutations before publication, preserve other viewers and leave the old swarm and plan behind.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// └── crates/jcode-app-core/src/server/client_session_tests/clear.rs
use super::*;
use crate::server::state::send_event_to_targets;

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn handle_clear_session(
    id: u64,
    client_selfdev: bool,
    client_session_id: &mut String,
    client_connection_id: &str,
    agent: &Arc<Mutex<Agent>>,
    provider: &Arc<dyn Provider>,
    registry: &mut Registry,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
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
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Arc<Mutex<Agent>> {
    let clear_start = Instant::now();
    let old_session_id = client_session_id.clone();
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "clear_start".to_string()),
            ("request_id", id.to_string()),
            ("session_id", old_session_id.clone()),
            ("client_connection_id", client_connection_id.to_string()),
            ("client_selfdev", client_selfdev.to_string()),
        ],
    );
    // Clearing the only window on a turn that waits for a limit reset ends that
    // turn, as Stop does. With another viewer attached the wait goes on.
    let shared =
        client_connections.read().await.values().any(|info| {
            info.client_id != client_connection_id && info.session_id == old_session_id
        });
    if !shared && crate::server::usage_limit_resume::has_pending_resume(&old_session_id) {
        if let Err(error) = crate::server::swarm::cancel_session_turn(&old_session_id).await {
            send_event_to_targets(
                [client_event_tx],
                crate::server::swarm::stop_not_saved(&old_session_id, &error),
            );
        }
        let released = agent.lock().await.turn_release_signal();
        if tokio::time::timeout(std::time::Duration::from_secs(5), released.claim())
            .await
            .is_err()
        {
            crate::logging::warn(&format!(
                "The waiting turn of {old_session_id} did not end before clear"
            ));
        }
    }
    let (preserve_debug, working_dir, replacement_lease) = {
        let agent_guard = agent.lock().await;
        let lease = match agent_guard.claim_runtime_mutation() {
            Ok(lease) => lease,
            Err(error) => {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        server_resumes: false,
                        id,
                        message: error.to_string(),
                        retry_after_secs: Some(1),
                    },
                );
                return Arc::clone(agent);
            }
        };
        (
            agent_guard.is_debug(),
            agent_guard.working_dir().map(str::to_string),
            lease,
        )
    };

    let new_registry = Registry::new(Arc::clone(provider)).await;
    let mut new_agent = Agent::new_with_initial_working_dir(
        Arc::clone(provider),
        new_registry.clone(),
        working_dir.as_deref(),
    );
    let new_id = new_agent.session_id().to_string();
    new_registry
        .register_mcp_tools_for_dir(
            Some(client_event_tx.clone()),
            Some(Arc::clone(mcp_pool)),
            Some(new_id.clone()),
            working_dir.as_deref().map(PathBuf::from),
        )
        .await;
    // A cleared lane kept its route and effort only when the connection's own
    // provider happened to hold them (1.12.2026: lanes lost effort on clear).
    let inherited = new_agent.inherit_model_choice_from(&*agent.lock().await);

    if client_selfdev {
        new_registry.register_selfdev_tools().await;
        new_agent.set_canary("self-dev");
    }
    if preserve_debug {
        new_agent.set_debug(true);
    }
    if let Err(error) = inherited.and_then(|()| persist_new_execution_session(&mut new_agent)) {
        if client_event_tx
            .send(ServerEvent::Error {
                id,
                message: format!("Failed to persist new execution session: {error:#}"),
                retry_after_secs: None,
                server_resumes: false,
            })
            .is_err()
        {
            crate::logging::warn(
                "Client disconnected before session persistence failure could be reported",
            );
        }
        return Arc::clone(agent);
    }

    // Reserve the fresh runtime before publication so a newly attached window
    // cannot start a turn before clear finishes its ready status/bookkeeping.
    let new_lease = match new_agent.claim_runtime_mutation() {
        Ok(lease) => lease,
        Err(error) => {
            send_event_to_targets(
                [client_event_tx],
                ServerEvent::Error {
                    server_resumes: false,
                    id,
                    message: error.to_string(),
                    retry_after_secs: None,
                },
            );
            return Arc::clone(agent);
        }
    };
    let new_agent = Arc::new(Mutex::new(new_agent));
    if let Err(error) = sessions
        .register_new(new_id.clone(), Arc::clone(&new_agent))
        .await
    {
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::Error {
                server_resumes: false,
                id,
                message: error.to_string(),
                retry_after_secs: None,
            },
        );
        return Arc::clone(agent);
    }
    crate::session_env::inherit_session_env(client_session_id, &new_id);
    registry.rebind_mcp_session(&new_id).await;
    // Detach only this connection. Other viewers keep the canonical source,
    // its event senders, credentials, shutdown signal, and swarm membership.
    unregister_session_event_sender(swarm_members, &old_session_id, client_connection_id).await;
    let retire_source = remove_detached_source_if_unclaimed(
        &old_session_id,
        client_connection_id,
        agent,
        sessions,
        client_connections,
    )
    .await;
    if retire_source {
        agent.lock().await.mark_closed();
    }
    crate::runtime_memory_log::emit_event(
        crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
            "session_cleared",
            "session_replaced_with_fresh_agent",
        )
        .with_session_id(new_id.clone())
        .force_attribution(),
    );
    {
        let agent_guard = new_agent.lock().await;
        register_session_interrupt_queue(
            soft_interrupt_queues,
            &new_id,
            agent_guard.soft_interrupt_queue(),
        )
        .await;

        let mut signals = shutdown_signals.write().await;
        if retire_source {
            signals.remove(client_session_id);
        }
        signals.insert(new_id.clone(), agent_guard.graceful_shutdown_signal());
        drop(signals);
        if retire_source {
            remove_background_tool_signal(client_session_id);
        }
        register_background_tool_signal(&new_id, agent_guard.background_tool_signal());
    }
    if retire_source {
        remove_session_interrupt_queue(soft_interrupt_queues, client_session_id).await;
    }

    // `/clear` creates a genuinely fresh session. Do not migrate the old
    // session's swarm membership or plan participation to the replacement:
    // doing so lets a subsequent plan snapshot repopulate the cleared UI.
    let (swarm_id_for_update, swarm_enabled, friendly_name) = {
        let mut members = swarm_members.write().await;
        let member = if retire_source {
            members.remove(&old_session_id)
        } else {
            members.get(&old_session_id).cloned()
        };
        match member {
            Some(member) => (member.swarm_id, member.swarm_enabled, member.friendly_name),
            None => (None, false, None),
        }
    };
    if retire_source {
        if let Some(ref swarm_id) = swarm_id_for_update {
            let mut swarms = swarms_by_id.write().await;
            if let Some(swarm) = swarms.get_mut(swarm_id) {
                swarm.remove(&old_session_id);
                if swarm.is_empty() {
                    swarms.remove(swarm_id);
                }
            }
        }
        file_touch.clear_session(&old_session_id).await;
        remove_session_channel_subscriptions(
            &old_session_id,
            channel_subscriptions,
            channel_subscriptions_by_session,
        )
        .await;
        if let Some(ref swarm_id) = swarm_id_for_update {
            remove_plan_participant(swarm_id, &old_session_id, swarm_plans).await;
        }
    }
    // The connection remains subscribed across `/clear`, so there is no later
    // subscribe request to register the replacement session. Register it as a
    // fresh root while deliberately leaving the old swarm and plan behind.
    ensure_client_swarm_member(
        &new_id,
        client_connection_id,
        &friendly_name,
        client_event_tx,
        &new_agent,
        swarm_enabled,
        swarm_members,
        swarms_by_id,
        event_history,
        event_counter,
        swarm_event_tx,
    )
    .await;
    update_member_status(
        &new_id,
        "ready",
        None,
        swarm_members,
        swarms_by_id,
        Some(event_history),
        Some(event_counter),
        Some(swarm_event_tx),
    )
    .await;

    *client_session_id = new_id.clone();
    {
        let mut connections = client_connections.write().await;
        if let Some(info) = connections.get_mut(client_connection_id) {
            crate::session::clear_window_closed(&new_id);
            info.session_id = new_id.clone();
            info.last_seen = Instant::now();
        }
    }
    send_event_to_targets(
        [client_event_tx],
        ServerEvent::SessionId {
            session_id: new_id.clone(),
        },
    );
    let observer = new_agent.lock().await.server_turn_observer();
    let (latest_turn_id, _) = observer.snapshot();
    send_event_to_targets(
        [client_event_tx],
        ServerEvent::TurnState {
            session_id: new_id,
            runtime_generation: observer.runtime_generation().to_string(),
            latest_turn_id,
            turn_id: None,
        },
    );
    send_event_to_targets([client_event_tx], ServerEvent::Done { id });
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "clear_done".to_string()),
            ("request_id", id.to_string()),
            ("old_session_id", old_session_id),
            ("new_session_id", client_session_id.clone()),
            ("client_connection_id", client_connection_id.to_string()),
            ("preserve_debug", preserve_debug.to_string()),
            (
                "swarm_id_updated",
                swarm_id_for_update.is_some().to_string(),
            ),
            ("elapsed_ms", clear_start.elapsed().as_millis().to_string()),
        ],
    );
    *registry = new_registry;
    drop(new_lease);
    drop(replacement_lease);
    new_agent
}
