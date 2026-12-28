// Purpose: Resolve worker policy, launch a visible or headless session and publish its initial swarm state.
// Invariants: Validate model and inherited restrictions before starting the worker and keep lane identity consistent across launch paths.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/spawn_model_selection.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// └── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
use super::*;

/// Look up the most recent terminal env snapshot for the live client connection
/// driving `session_id`, so spawn hooks target that client's terminal instead
/// of the long-lived server's stale startup env (#405). Prefers the most
/// recently seen connection when a session has more than one client attached.
async fn client_terminal_env_for_session(
    session_id: &str,
    client_connections: &ClientConnections,
) -> Vec<(String, String)> {
    let connections = client_connections.read().await;
    connections
        .values()
        .filter(|info| info.session_id == session_id && !info.terminal_env.is_empty())
        .max_by_key(|info| info.last_seen)
        .map_or_else(Vec::new, |info| info.terminal_env.clone())
}

#[expect(
    clippy::too_many_arguments,
    reason = "server-side swarm spawning needs session, swarm state, provider, and event sinks together"
)]
pub(in crate::server) async fn spawn_swarm_agent(
    req_session_id: &str,
    swarm_id: &str,
    lane_id: Option<String>,
    working_dir: Option<String>,
    initial_message: Option<String>,
    spawn_mode: Option<SwarmSpawnMode>,
    requested_model: Option<String>,
    requested_effort: Option<String>,
    label: Option<String>,
    agent: Option<String>,
    sessions: &SessionAgents,
    global_session_id: &Arc<RwLock<String>>,
    provider_template: &Arc<dyn Provider>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
    soft_interrupt_queues: &SessionInterruptQueues,
    client_connections: &ClientConnections,
) -> anyhow::Result<String> {
    let agents_config = &crate::config::config().agents;
    agents_config
        .validate_swarm_model_request(requested_model.as_deref())
        .map_err(anyhow::Error::msg)?;
    let coordinator_dir =
        resolve_spawn_working_dir(None, req_session_id, sessions, swarm_members).await;
    let resolved_working_dir =
        resolve_spawn_working_dir(working_dir, req_session_id, sessions, swarm_members).await;
    let coordinator = resolve_coordinator_spawn_identity(req_session_id, sessions).await?;
    let coordinator_is_canary = coordinator.is_canary;
    // Capture the requesting client's terminal env so spawn hooks place the new
    // window in the terminal the user is attached to, not the server's stale
    // startup env (#405).
    let client_terminal_env =
        client_terminal_env_for_session(req_session_id, client_connections).await;
    let configured_swarm_model =
        session_swarm_model(req_session_id, sessions, agents_config.swarm_model.clone()).await;
    let resolved_spawn_mode = resolve_swarm_spawn_mode(spawn_mode, agents_config.swarm_spawn_mode);
    let (mut worker_profile, definition_request) = swarm_spawn_profile::resolve_spawn(
        agent.as_deref(),
        coordinator_dir.as_deref(),
        agents_config,
        requested_model,
        requested_effort,
        matches!(
            resolved_spawn_mode,
            SwarmSpawnMode::Visible | SwarmSpawnMode::Auto
        ),
    )?;
    swarm_spawn_profile::inherit_parent_policy(req_session_id, &mut worker_profile)?;
    let requested_model = definition_request.model;
    let requested_effort = definition_request.effort;
    let selection = resolve_swarm_spawn_selection(
        requested_model.clone(),
        configured_swarm_model.clone(),
        &coordinator,
    );
    let spawn_effort = resolve_swarm_spawn_effort(
        requested_effort.as_deref(),
        agents_config.swarm_effort.as_deref(),
    );
    crate::logging::info(&format!(
        "Swarm spawn model resolution: requested_model={:?} requested_effort={:?} configured_swarm_effort={:?} configured_swarm_model={:?} coordinator_model={:?} coordinator_provider_key={:?} coordinator_route={:?} -> spawn_model={:?} spawn_provider_key={:?} spawn_route={:?}",
        requested_model,
        requested_effort,
        agents_config.swarm_effort,
        configured_swarm_model,
        coordinator.model,
        coordinator.provider_key,
        coordinator.route_api_method,
        selection.model,
        selection.provider_key,
        selection.route_api_method,
    ));

    // Validate the explicit lane before allocating or launching a worker.
    let mut startup_message = if let Some(lane_id) = lane_id.as_deref() {
        let brief = crate::server::swarm_todo_link::assignment_brief(req_session_id, lane_id, "")
            .ok_or_else(|| anyhow::anyhow!("Todo lane {lane_id} has no open tasks"))?;
        Some(crate::server::swarm_todo_link::spawn_lane_message(
            initial_message.as_deref(),
            &brief,
        ))
    } else {
        initial_message.clone()
    };

    // A window restores the model in a process of its own and only logs when that
    // fails, so find out before it opens.
    if matches!(
        resolved_spawn_mode,
        SwarmSpawnMode::Visible | SwarmSpawnMode::Auto
    ) {
        let worker = provider_template.fork();
        crate::server::headless::select_worker_model(&selection, |request, _| {
            let switched = crate::provider::set_model_with_auth_refresh(worker.as_ref(), request);
            (switched, worker.model())
        })?;
    }

    let visible_spawn = match resolved_spawn_mode {
        // Inline workers run in-process like headless ones; the difference is
        // purely how the coordinator renders them (a live inline gallery).
        SwarmSpawnMode::Headless | SwarmSpawnMode::Inline => {
            Err(anyhow::anyhow!("headless spawn requested"))
        }
        SwarmSpawnMode::Visible | SwarmSpawnMode::Auto => prepare_visible_spawn_session(
            resolved_working_dir.as_deref(),
            &selection,
            spawn_effort.as_deref(),
            &coordinator.accounts,
            coordinator_is_canary,
            startup_message.as_deref(),
            |session_id, cwd, selfdev_requested, provider_key| {
                crate::session_env::inherit_session_env(req_session_id, session_id);
                if let Some(worker) = worker_profile.as_ref() {
                    swarm_spawn_profile::persist_to_prepared(session_id, worker)?;
                }
                if let Some(lane_id) = lane_id.as_deref() {
                    let brief = crate::server::swarm_todo_link::seed_spawn_lane(
                        req_session_id,
                        session_id,
                        lane_id,
                    )?;
                    let message = crate::server::swarm_todo_link::spawn_lane_message(
                        initial_message.as_deref(),
                        &brief,
                    );
                    persist_headed_startup_message(session_id, &message);
                }
                // Tag the headed window as a swarm-agent spawn so spawn hooks
                // and terminals can identify and reroute it (JCODE_SPAWN_*).
                crate::hooks::register_swarm_identity(
                    session_id,
                    crate::server::swarm::swarm_hooks::worker_identity(
                        swarm_id,
                        req_session_id,
                        label.as_deref(),
                        agent
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty()),
                    ),
                );
                let context = crate::server::swarm::swarm_hooks::spawn_context(
                    swarm_id,
                    req_session_id,
                    label.as_deref(),
                )
                .with_client_terminal_env(client_terminal_env.clone());
                spawn_visible_session_window_with_context(
                    session_id,
                    cwd,
                    selfdev_requested,
                    provider_key,
                    &context,
                )
            },
        ),
    };

    let (new_session_id, is_headless_fallback) = match visible_spawn {
        Ok((new_session_id, true)) => Ok((new_session_id, false)),
        Ok((_, false)) | Err(_) => {
            let cmd = if let Some(ref dir) = resolved_working_dir {
                format!("create_session:{dir}")
            } else {
                "create_session".to_string()
            };
            crate::server::headless::create_headless_session(
                sessions,
                global_session_id,
                provider_template,
                &cmd,
                swarm_members,
                swarms_by_id,
                swarm_coordinators,
                swarm_plans,
                soft_interrupt_queues,
                coordinator_is_canary,
                selection,
                spawn_effort.clone(),
                coordinator.accounts.clone(),
                Some(Arc::clone(mcp_pool)),
                Some(req_session_id.to_string()),
                crate::server::headless::HeadlessMemoryScope::RealProject,
                worker_profile.clone(),
                Some(crate::server::swarm::swarm_hooks::worker_identity(
                    swarm_id,
                    req_session_id,
                    label.as_deref(),
                    agent
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty()),
                )),
            )
            .await
            .and_then(|result_json| {
                let value = serde_json::from_str::<serde_json::Value>(&result_json)
                    .map_err(|_| anyhow::anyhow!("Failed to parse spawned session id"))?;
                value
                    .get("session_id")
                    .and_then(|session_id| session_id.as_str())
                    .map(|session_id| (session_id.to_string(), true))
                    .ok_or_else(|| anyhow::anyhow!("Failed to parse spawned session id"))
            })
        }
    }?;

    if is_headless_fallback && let Some(lane_id) = lane_id.as_deref() {
        let brief = crate::server::swarm_todo_link::seed_spawn_lane(
            req_session_id,
            &new_session_id,
            lane_id,
        )?;
        startup_message = Some(crate::server::swarm_todo_link::spawn_lane_message(
            initial_message.as_deref(),
            &brief,
        ));
    }
    {
        let mut plans = swarm_plans.write().await;
        if let Some(plan) = plans.get_mut(swarm_id)
            && (!plan.items.is_empty() || !plan.participants.is_empty())
        {
            plan.participants.insert(req_session_id.to_string());
            plan.participants.insert(new_session_id.clone());
        }
    }

    broadcast_swarm_plan(
        swarm_id,
        Some("participant_spawned".to_string()),
        swarm_plans,
        swarm_members,
        swarms_by_id,
    )
    .await;
    if !is_headless_fallback {
        register_visible_spawned_member(
            &new_session_id,
            swarm_id,
            resolved_working_dir.as_deref(),
            startup_message.is_some(),
            Some(req_session_id),
            swarm_members,
            swarms_by_id,
            event_history,
            event_counter,
            swarm_event_tx,
        )
        .await;
    }
    // Label the worker with what it was spawned for so the swarm strip and
    // member lists can show the task, not just the animal name. An explicit
    // spawn `label` wins; otherwise the label is derived from the initial prompt.
    if let Some(label_text) = label.as_deref().or(initial_message.as_deref()) {
        set_member_task_label(&new_session_id, label_text, swarm_members).await;
    }
    crate::server::swarm::swarm_hooks::worker_spawned(
        &crate::server::swarm::swarm_hooks::SpawnedWorker::new(
            &new_session_id,
            swarm_id,
            req_session_id,
            label.as_deref(),
            agent
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty()),
            if is_headless_fallback {
                if resolved_spawn_mode == SwarmSpawnMode::Inline {
                    "inline"
                } else {
                    "headless"
                }
            } else {
                "visible"
            },
            coordinator_dir.as_deref(),
        ),
    );
    let swarm_state = SwarmState {
        members: Arc::clone(swarm_members),
        swarms_by_id: Arc::clone(swarms_by_id),
        plans: Arc::clone(swarm_plans),
        coordinators: Arc::clone(swarm_coordinators),
    };
    persist_swarm_state_for(swarm_id, &swarm_state).await;

    if let Some(initial_msg) = startup_message
        && is_headless_fallback
    {
        record_swarm_event_for_session(
            &new_session_id,
            SwarmEventType::MemberChange {
                action: "joined".to_string(),
            },
            swarm_members,
            event_history,
            event_counter,
            swarm_event_tx,
        )
        .await;

        let agent_arc = {
            let agent_sessions = sessions.read().await;
            agent_sessions.get(&new_session_id).cloned()
        };
        if let Some(agent_arc) = agent_arc {
            let held = Arc::clone(&agent_arc).lock_owned().await;
            let publication = crate::server::swarm::begin_turn_publication(&new_session_id).await;
            let detail = Some(truncate_detail(&initial_msg, 120));
            let mut swarm = crate::server::live_turn::LiveTurnSwarmContext::new(
                swarm_members,
                swarms_by_id,
                event_history,
                event_counter,
                swarm_event_tx,
            );
            swarm.recovery_swarm = Some(swarm_state);
            crate::server::live_turn::spawn_tracked_live_turn_with_publication(
                &new_session_id,
                held,
                crate::server::live_turn::LiveTurnInput {
                    message: initial_msg,
                    images: Vec::new(),
                    inline_html: false,
                    system_reminder: None,
                    display_role: Some(crate::session::StoredDisplayRole::System),
                    status_detail: detail,
                    delivery: None,
                },
                swarm,
                publication,
            )
            .await;
        }
    }

    Ok(new_session_id)
}
