// Purpose: Restore into a detached agent, publish runtime controls and replay history, routing and swarm state.
// Invariants: Capture route facts before publication, release reservations before history I/O and schedule persistence even if replay fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session_rename.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// └── crates/jcode-app-core/src/server/client_session/resume.rs
use super::*;
use crate::server::state::send_event_to_targets;

use crate::server::client_state::{
    handle_get_history, send_resume_todos, spawn_model_prefetch_update,
};

#[allow(clippy::too_many_arguments)]
pub(super) async fn restore_session(
    id: u64,
    session_id: String,
    working_dir_override: Option<&str>,
    history_base: Option<crate::protocol::HistoryBase>,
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
    incoming_client_instance_id: Option<String>,
    resume_guard: crate::server::session_manager::SessionReservation<'_>,
    resume_start: Instant,
) -> Result<Arc<Mutex<Agent>>> {
    // A connection may share its source with other windows. Never restore a
    // different session into that published Arc: doing so silently changes
    // every observer's runtime beneath its still-old session ID.
    let source_agent = agent;
    let restored_registry = Registry::new(Arc::clone(provider)).await;
    let mut detached = Agent::new(provider.fork(), restored_registry.clone());
    if let Ok(source) = source_agent.try_lock() {
        detached.set_debug(source.is_debug());
    }
    let pre_lock_ms = resume_start.elapsed().as_millis();
    crate::logging::info(&format!(
        "[TIMING] resume pre-restore: session={}, pre_lock={}ms",
        session_id, pre_lock_ms
    ));
    let restored = resume_guard
        .restore_new(detached, working_dir_override, *client_selfdev)
        .await;
    let (restored_agent, result, is_canary, restore_lease) = match restored {
        Ok((restored_agent, previous, canary, lease)) => {
            (restored_agent, Ok(previous), canary, Some(lease))
        }
        Err(error) => (Arc::clone(source_agent), Err(error), false, None),
    };
    let agent = &restored_agent;

    let was_interrupted = match &result {
        Ok(status) => {
            let agent_guard = agent.lock().await;
            restored_session_was_interrupted(&session_id, status, &agent_guard)
        }
        Err(_) => false,
    };

    if result.is_ok() && is_canary {
        *client_selfdev = true;
        restored_registry.register_selfdev_tools().await;
    }

    let restored_ms = resume_start.elapsed().as_millis();
    match result {
        Ok(_prev_status) => {
            // Snapshot everything needed by the remainder of attachment before
            // publishing this agent. Recovery/background work can start a turn
            // as soon as it is registered and hold its mutex for minutes. The
            // socket reader must not wait for that turn after sending History.
            let (model_changed, mcp_working_dir) = {
                let guard = agent.lock().await;
                (
                    crate::server::provider_control::model_changed_snapshot(id, &guard),
                    guard.working_dir().map(PathBuf::from),
                )
            };
            let old_session_id = client_session_id.clone();
            if old_session_id != session_id {
                drop(crate::tool::sdk::ConnectionGuard(
                    client_connection_id.to_string(),
                ));
            }
            *client_session_id = session_id.clone();
            let attach_start = Instant::now();
            let mut attach_laps: Vec<(&'static str, u128)> = Vec::new();
            let mut attach_lap = Instant::now();
            let mut lap = |name: &'static str| {
                attach_laps.push((name, attach_lap.elapsed().as_millis()));
                attach_lap = Instant::now();
            };

            resume_guard.publish(Arc::clone(agent)).await?;
            *registry = restored_registry.clone();
            lap("sessions");
            crate::runtime_memory_log::emit_event(
                crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                    "session_resumed",
                    "existing_session_attached",
                )
                .with_session_id(session_id.clone())
                .force_attribution(),
            );
            lap("signals");
            {
                let mut connections = client_connections.write().await;
                if let Some(info) = connections.get_mut(client_connection_id) {
                    crate::session::clear_window_closed(&session_id);
                    info.session_id = session_id.clone();
                    info.client_instance_id = incoming_client_instance_id.clone();
                    info.last_seen = Instant::now();
                }
            }

            unregister_session_event_sender(swarm_members, &old_session_id, client_connection_id)
                .await;
            let retired_source = remove_detached_source_if_unclaimed(
                &old_session_id,
                client_connection_id,
                source_agent,
                sessions,
                client_connections,
            )
            .await;
            if retired_source {
                source_agent.lock().await.mark_closed();
                rename_shutdown_signal(shutdown_signals, &old_session_id, &session_id).await;
                rename_session_interrupt_queue(soft_interrupt_queues, &old_session_id, &session_id)
                    .await;
                let rename = rename_swarm_member_session(
                    &old_session_id,
                    &session_id,
                    swarm_members,
                    swarms_by_id,
                )
                .await;
                lap("swarm_rename");
                remove_session_channel_subscriptions(
                    &old_session_id,
                    channel_subscriptions,
                    channel_subscriptions_by_session,
                )
                .await;
                file_touch.clear_session(&old_session_id).await;
                let abandoned_swarm_id = rename
                    .old_swarm_id
                    .clone()
                    .filter(|old| rename.new_swarm_id.as_ref() != Some(old));
                {
                    let mut coordinators = swarm_coordinators.write().await;
                    // The temporary connection's own swarm is abandoned on resume.
                    // Renaming its coordinator entry would make the resumed session
                    // coordinate a swarm it never joined (issue #1650).
                    if let Some(abandoned) = abandoned_swarm_id.as_ref()
                        && coordinators.get(abandoned) == Some(&old_session_id)
                    {
                        coordinators.remove(abandoned);
                    }
                    for coordinator in coordinators.values_mut() {
                        if *coordinator == old_session_id {
                            *coordinator = session_id.clone();
                        }
                    }
                }
                if let Some(healed) = rename.healed_swarm_id.as_ref() {
                    remove_plan_participant(healed, &session_id, swarm_plans).await;
                    let mut coordinators = swarm_coordinators.write().await;
                    if coordinators.get(healed) == Some(&session_id) {
                        coordinators.remove(healed);
                    }
                }
                if let Some(abandoned) = abandoned_swarm_id.as_ref() {
                    remove_plan_participant(abandoned, &old_session_id, swarm_plans).await;
                }
                for stale_swarm_id in abandoned_swarm_id
                    .iter()
                    .chain(rename.healed_swarm_id.iter())
                    .filter(|stale| rename.new_swarm_id.as_ref() != Some(*stale))
                {
                    let swarm_state = SwarmState {
                        members: Arc::clone(swarm_members),
                        swarms_by_id: Arc::clone(swarms_by_id),
                        plans: Arc::clone(swarm_plans),
                        coordinators: Arc::clone(swarm_coordinators),
                    };
                    persist_swarm_state_for(stale_swarm_id, &swarm_state).await;
                    broadcast_swarm_status(stale_swarm_id, swarm_members, swarms_by_id).await;
                }
                lap("swarm_cleanup");
                update_member_status(
                    &session_id,
                    "ready",
                    None,
                    swarm_members,
                    swarms_by_id,
                    Some(event_history),
                    Some(event_counter),
                    Some(swarm_event_tx),
                )
                .await;
                lap("member_status");
                if let Some(swarm_id) = {
                    let members = swarm_members.read().await;
                    members
                        .get(&session_id)
                        .and_then(|member| member.swarm_id.clone())
                } {
                    rename_plan_participant(&swarm_id, &old_session_id, &session_id, swarm_plans)
                        .await;
                    reclaim_coordinator_slot_on_resume(
                        &swarm_id,
                        &session_id,
                        swarm_members,
                        swarm_coordinators,
                    )
                    .await;
                    let swarm_state = SwarmState {
                        members: Arc::clone(swarm_members),
                        swarms_by_id: Arc::clone(swarms_by_id),
                        plans: Arc::clone(swarm_plans),
                        coordinators: Arc::clone(swarm_coordinators),
                    };
                    persist_swarm_state_for(&swarm_id, &swarm_state).await;
                }
                lap("swarm_persist");
            } else {
                ensure_client_swarm_member(
                    &session_id,
                    client_connection_id,
                    &None,
                    client_event_tx,
                    agent,
                    false,
                    swarm_members,
                    swarms_by_id,
                    event_history,
                    event_counter,
                    swarm_event_tx,
                )
                .await;
            }
            {
                let owner = agent.lock().await;
                shutdown_signals
                    .write()
                    .await
                    .insert(session_id.clone(), owner.graceful_shutdown_signal());
                register_session_interrupt_queue(
                    soft_interrupt_queues,
                    &session_id,
                    owner.soft_interrupt_queue(),
                )
                .await;
                // Recovery may lock the agent before the connection refreshes its controls.
                crate::server::SessionControlHandle::new(
                    &session_id,
                    owner.soft_interrupt_queue(),
                    owner.background_tool_signal(),
                    owner.graceful_shutdown_signal(),
                )
                .with_provider(owner.provider_handle());
            }

            register_session_event_sender(
                swarm_members,
                &session_id,
                client_connection_id,
                client_event_tx.clone(),
            )
            .await;
            lap("event_sender");

            // The runtime and attachment bookkeeping are now published. Do not
            // serialize history I/O, MCP discovery, or a recovery provider turn.
            drop(resume_guard);
            drop(restore_lease);

            // Route metadata was captured before the restored agent became
            // available to recovery workers.

            lap("agent_route");
            let attach_ms = attach_start.elapsed().as_millis();
            if attach_ms >= 100 {
                crate::logging::info(&format!(
                    "[TIMING] resume attach laps: session={session_id}, total={attach_ms}ms, {}",
                    attach_laps
                        .iter()
                        .map(|(name, ms)| format!("{name}={ms}ms"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }
            let pre_history_ms = resume_start.elapsed().as_millis();
            let history_result = async {
                send_resume_todos(&session_id, writer).await?;
                handle_get_history(
                    id,
                    &session_id,
                    false,
                    agent,
                    provider,
                    sessions,
                    client_connections,
                    client_count,
                    writer,
                    server_name,
                    server_icon,
                    Some(was_interrupted),
                    supports_pdf_panels,
                    supports_turn_identity,
                    history_base,
                )
                .await
            }
            .await;
            // Persist even if history delivery failed, but do not make inbound
            // controls wait for a recovery turn that already owns the agent.
            let persist_agent = Arc::clone(agent);
            let drain_session_id = session_id.clone();
            let swarm = crate::server::live_turn::LiveTurnSwarmContext::new(
                swarm_members,
                swarms_by_id,
                event_history,
                event_counter,
                swarm_event_tx,
            );
            crate::runtime_activity::spawn(async move {
                let mut guard = persist_agent.lock().await;
                crate::server::run_blocking_io(|| guard.persist_restored_session());
                drop(guard);
                swarm.joined(&drain_session_id).await;
                // A wait the previous daemon parked has no runner here, and
                // its record refuses every automatic turn below.
                crate::server::headless_recovery::restore_parked_wait_on_attach(
                    &drain_session_id,
                    &persist_agent,
                    swarm.clone(),
                )
                .await;
                // A completion that found the agent locked by the history
                // send or this persist is queued with no turn to drain it.
                crate::server::live_turn::run_stranded_background_completions(
                    drain_session_id,
                    persist_agent,
                    swarm,
                )
                .await;
            });
            history_result?;
            let history_sent_ms = resume_start.elapsed().as_millis();
            send_event_to_targets([client_event_tx], ServerEvent::Done { id });
            // Re-send the swarm plan AFTER the History payload: the client
            // clears its plan snapshot on session change, so without this the
            // plan graph would stay blank until the next plan mutation.
            send_swarm_plan_to_session(&session_id, swarm_members, swarm_plans).await;
            // Issue #1651: a resumed owner learns which idle headless workers
            // the last restart stopped.
            notify_owner_of_unrestored_idle_workers(
                &session_id,
                &SwarmState {
                    members: Arc::clone(swarm_members),
                    swarms_by_id: Arc::clone(swarms_by_id),
                    plans: Arc::clone(swarm_plans),
                    coordinators: Arc::clone(swarm_coordinators),
                },
                sessions,
                soft_interrupt_queues,
            )
            .await;
            // Report the restored route for the same reason: a resuming client
            // never saw a ModelChanged, so it would keep budgeting the session
            // from its own inert provider and fall back to the generic 200K
            // default. Measured: a route whose catalog entry carries 1000000
            // displayed 200000 after every resume.
            send_event_to_targets([client_event_tx], model_changed);
            // Resolve project-local MCP config against the restored session's
            // working dir captured before publication (issue #420).
            session_mcp::register(
                agent,
                &restored_registry,
                client_event_tx,
                mcp_pool,
                &session_id,
                mcp_working_dir,
            )
            .await;
            spawn_model_prefetch_update(Arc::clone(provider), Arc::clone(agent));
            crate::logging::event_info(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "resume_restored_done".to_string()),
                    ("request_id", id.to_string()),
                    ("old_session_id", old_session_id),
                    ("target_session_id", session_id.clone()),
                    ("client_connection_id", client_connection_id.to_string()),
                    ("was_interrupted", was_interrupted.to_string()),
                    ("restored_ms", restored_ms.to_string()),
                    ("pre_history_ms", pre_history_ms.to_string()),
                    ("history_sent_ms", history_sent_ms.to_string()),
                    ("elapsed_ms", resume_start.elapsed().as_millis().to_string()),
                ],
            );
        }
        Err(error) => {
            send_event_to_targets(
                [client_event_tx],
                ServerEvent::Error {
                    id,
                    message: format!(
                        "Failed to restore session: {}",
                        crate::util::format_error_chain(&error)
                    ),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            );
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "resume_restore_failed".to_string()),
                    ("request_id", id.to_string()),
                    ("target_session_id", session_id),
                    ("client_connection_id", client_connection_id.to_string()),
                    ("error", crate::util::format_error_chain(&error)),
                    ("elapsed_ms", resume_start.elapsed().as_millis().to_string()),
                ],
            );
            return Ok(Arc::clone(source_agent));
        }
    }

    Ok(Arc::clone(agent))
}
