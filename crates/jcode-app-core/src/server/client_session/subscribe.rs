// Purpose: Bind the subscriber to its working directory, swarm, MCP tools and readiness state.
// Invariants: Resolve one effective directory, avoid waiting on busy agents and send the bound session identifier before Done.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_mcp.rs
// ├── crates/jcode-app-core/src/server/client_session_rename.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/subscribe_working_dir.rs
// ├── crates/jcode-app-core/src/server/subscription_readiness.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// └── crates/jcode-app-core/src/server/client_session_tests/working_dir.rs
use super::*;
use crate::server::state::send_event_to_targets;

fn current_working_dir(agent: &Mutex<Agent>) -> Option<String> {
    let Ok(guard) = agent.try_lock() else {
        return None;
    };
    guard.working_dir().map(str::to_string)
}

pub(super) fn apply_or_defer_subscribe_working_dir(
    agent: &Arc<Mutex<Agent>>,
    working_dir: &str,
    session_id: &str,
) {
    let home = jcode_env::home_dir();
    if let Ok(mut agent_guard) = agent.try_lock() {
        match subscribe_working_dir_replacement(
            agent_guard.working_dir(),
            working_dir,
            home.as_deref(),
        ) {
            Some(accepted) => agent_guard.set_working_dir(&accepted),
            None => {
                if let Some(current) = agent_guard.working_dir()
                    && current != working_dir
                {
                    log_ignored_subscribe_working_dir(session_id, current, working_dir);
                }
            }
        }
        return;
    }

    let agent = Arc::clone(agent);
    let working_dir = working_dir.to_string();
    let session_id = session_id.to_string();
    crate::runtime_activity::spawn(async move {
        let mut agent_guard = agent.lock().await;
        match subscribe_working_dir_replacement(
            agent_guard.working_dir(),
            &working_dir,
            home.as_deref(),
        ) {
            Some(accepted) => {
                agent_guard.set_working_dir(&accepted);
                crate::logging::info(&format!(
                    "Applied deferred subscribe working directory for session {}",
                    session_id
                ));
            }
            None => {
                if let Some(current) = agent_guard.working_dir()
                    && current != working_dir
                {
                    log_ignored_subscribe_working_dir(&session_id, current, &working_dir);
                }
            }
        }
    });
}

fn apply_or_defer_subscribe_selfdev(agent: &Arc<Mutex<Agent>>, session_id: &str) {
    if let Ok(mut agent_guard) = agent.try_lock() {
        if !agent_guard.is_canary() {
            agent_guard.set_canary("self-dev");
        }
        return;
    }

    let agent = Arc::clone(agent);
    let session_id = session_id.to_string();
    crate::runtime_activity::spawn(async move {
        let mut agent_guard = agent.lock().await;
        if !agent_guard.is_canary() {
            agent_guard.set_canary("self-dev");
        }
        crate::logging::info(&format!(
            "Applied deferred self-dev subscribe metadata for session {}",
            session_id
        ));
    });
}

#[allow(clippy::too_many_arguments)]
pub(in crate::server) async fn handle_subscribe(
    id: u64,
    subscribe_working_dir: Option<String>,
    selfdev: Option<bool>,
    register_mcp_tools: bool,
    client_selfdev: &mut bool,
    client_session_id: &str,
    client_connection_id: &str,
    friendly_name: &Option<String>,
    agent: &Arc<Mutex<Agent>>,
    registry: &Registry,
    swarm_enabled: bool,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &SessionInterruptQueues,
) {
    let subscribe_start = Instant::now();
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "subscribe_start".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
            ("client_connection_id", client_connection_id.to_string()),
            (
                "working_dir_set",
                subscribe_working_dir.is_some().to_string(),
            ),
            ("register_mcp_tools", register_mcp_tools.to_string()),
            ("swarm_enabled", swarm_enabled.to_string()),
        ],
    );
    let inserted_swarm_member = ensure_client_swarm_member(
        client_session_id,
        client_connection_id,
        friendly_name,
        client_event_tx,
        agent,
        swarm_enabled,
        swarm_members,
        swarms_by_id,
        event_history,
        event_counter,
        swarm_event_tx,
    )
    .await;

    if let Some(ref dir) = subscribe_working_dir {
        apply_or_defer_subscribe_working_dir(agent, dir, client_session_id);

        // Swarm grouping must use the *bound* directory, not the raw report, or
        // a home-dir subscribe would still re-key the session's swarm even
        // though its agent stayed in the project (issue #481).
        let bound_dir = {
            let current = current_working_dir(agent);
            effective_subscribe_working_dir(
                current.as_deref(),
                dir,
                jcode_env::home_dir().as_deref(),
            )
        };
        let new_path = PathBuf::from(&bound_dir);
        let mut old_swarm_id: Option<String> = None;
        let mut updated_swarm_id: Option<String> = None;
        {
            let mut members = swarm_members.write().await;
            if let Some(member) = members.get_mut(client_session_id) {
                old_swarm_id = member.swarm_id.clone();
                // Existing members include reconnects and daemon-restored
                // sessions. Keep their persisted swarm id so an intentional
                // resume retains its workers and plan. Only a newly inserted
                // root receives the new session-scoped identity.
                let new_swarm_id = if inserted_swarm_member {
                    swarm_id_for_session(client_session_id)
                } else {
                    member
                        .swarm_id
                        .clone()
                        .or_else(|| swarm_id_for_session(client_session_id))
                };
                member.working_dir = Some(new_path);
                member.swarm_id = if member.swarm_enabled {
                    new_swarm_id.clone()
                } else {
                    None
                };
                updated_swarm_id = member.swarm_id.clone();
            }
        }

        if let Some(ref old_id) = old_swarm_id {
            if updated_swarm_id.as_ref() != Some(old_id) {
                remove_session_channel_subscriptions(
                    client_session_id,
                    channel_subscriptions,
                    channel_subscriptions_by_session,
                )
                .await;
            }
            let mut swarms = swarms_by_id.write().await;
            if let Some(swarm) = swarms.get_mut(old_id) {
                swarm.remove(client_session_id);
                if swarm.is_empty() {
                    swarms.remove(old_id);
                }
            }
        }

        if let Some(ref new_id) = updated_swarm_id {
            let mut swarms = swarms_by_id.write().await;
            swarms
                .entry(new_id.clone())
                .or_insert_with(HashSet::new)
                .insert(client_session_id.to_string());
        }

        if updated_swarm_id != old_swarm_id {
            crate::logging::event_info(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "subscribe_swarm_changed".to_string()),
                    ("session_id", client_session_id.to_string()),
                    ("client_connection_id", client_connection_id.to_string()),
                    (
                        "old_swarm_id",
                        old_swarm_id.clone().unwrap_or_else(|| "none".to_string()),
                    ),
                    (
                        "new_swarm_id",
                        updated_swarm_id
                            .clone()
                            .unwrap_or_else(|| "none".to_string()),
                    ),
                ],
            );
            let mut members = swarm_members.write().await;
            if let Some(member) = members.get_mut(client_session_id) {
                member.role = "agent".to_string();
            }
        }

        if let Some(old_id) = old_swarm_id.clone() {
            let was_coordinator = {
                let coordinators = swarm_coordinators.read().await;
                coordinators
                    .get(&old_id)
                    .map(|session_id| session_id == client_session_id)
                    .unwrap_or(false)
            };
            if was_coordinator {
                let mut new_coordinator: Option<String> = None;
                {
                    let swarms = swarms_by_id.read().await;
                    if let Some(swarm) = swarms.get(&old_id) {
                        new_coordinator = swarm.iter().min().cloned();
                    }
                }
                {
                    let mut coordinators = swarm_coordinators.write().await;
                    coordinators.remove(&old_id);
                    if let Some(ref new_id) = new_coordinator {
                        coordinators.insert(old_id.clone(), new_id.clone());
                    }
                }
                if let Some(new_id) = new_coordinator.clone() {
                    let members = swarm_members.read().await;
                    if let Some(member) = members.get(&new_id) {
                        send_event_to_targets(
                            [&member.event_tx],
                            ServerEvent::Notification {
                                from_session: new_id.clone(),
                                from_name: member.friendly_name.clone(),
                                notification_type: NotificationType::Message {
                                    scope: Some("swarm".to_string()),
                                    channel: None,
                                    tldr: None,
                                },
                                message: "You are now the coordinator for this swarm.".to_string(),
                            },
                        );
                    }
                }
            }
        }

        if let Some(old_id) = old_swarm_id.clone() {
            if updated_swarm_id.as_ref() != Some(&old_id) {
                remove_plan_participant(&old_id, client_session_id, swarm_plans).await;
                let swarm_state = SwarmState {
                    members: Arc::clone(swarm_members),
                    swarms_by_id: Arc::clone(swarms_by_id),
                    plans: Arc::clone(swarm_plans),
                    coordinators: Arc::clone(swarm_coordinators),
                };
                persist_swarm_state_for(&old_id, &swarm_state).await;
            }
            broadcast_swarm_status(&old_id, swarm_members, swarms_by_id).await;
        }
        if let Some(new_id) = updated_swarm_id
            && old_swarm_id.as_ref() != Some(&new_id)
        {
            broadcast_swarm_status(&new_id, swarm_members, swarms_by_id).await;
        }
    }

    // A TUI that reloads itself reconnects, then its old process exits and the
    // disconnect cleanup removes the member and clears the coordinator slot,
    // before the new process subscribes again. Reclaim on every subscribe, not
    // only on the resume path, so the owner always ends up holding its slot.
    let subscribed_swarm_id = swarm_members
        .read()
        .await
        .get(client_session_id)
        .and_then(|member| member.swarm_id.clone());
    if let Some(swarm_id) = subscribed_swarm_id {
        reclaim_coordinator_slot_on_resume(
            &swarm_id,
            client_session_id,
            swarm_members,
            swarm_coordinators,
        )
        .await;
    }

    let should_selfdev = *client_selfdev || matches!(selfdev, Some(true));

    if should_selfdev {
        *client_selfdev = true;
        apply_or_defer_subscribe_selfdev(agent, client_session_id);
        registry.register_selfdev_tools().await;
    }

    let mcp_register_ms = if register_mcp_tools {
        let mcp_register_start = Instant::now();
        // Resolve project-local MCP config against the session working dir,
        // not the server process cwd (issue #420). Prefer the subscribe
        // request's dir; fall back to the agent's stored session dir.
        let mcp_working_dir = match subscribe_working_dir.as_ref() {
            // Resolve against the bound directory so a rejected home-dir report
            // cannot point project-local MCP discovery at home (issue #481).
            Some(dir) => {
                let current = current_working_dir(agent);
                Some(PathBuf::from(effective_subscribe_working_dir(
                    current.as_deref(),
                    dir,
                    jcode_env::home_dir().as_deref(),
                )))
            }
            None => current_working_dir(agent).map(PathBuf::from).or_else(|| {
                crate::server::run_blocking_io(|| {
                    crate::session::Session::load_startup_stub(client_session_id)
                })
                .map(Some)
                .unwrap_or_else(|error| {
                    crate::logging::warn(&format!(
                        "Failed to load MCP session fallback for {client_session_id}: {error}"
                    ));
                    None
                })
                .and_then(|session| session.working_dir.map(PathBuf::from))
            }),
        };
        session_mcp::register(
            agent,
            registry,
            client_event_tx,
            mcp_pool,
            client_session_id,
            mcp_working_dir,
        )
        .await;
        mcp_register_start.elapsed().as_millis()
    } else {
        0
    };

    crate::logging::info(&format!(
        "[TIMING] handle_subscribe: session={}, working_dir_set={}, selfdev={}, mcp_register={}ms, total={}ms",
        client_session_id,
        subscribe_working_dir.is_some(),
        should_selfdev,
        mcp_register_ms,
        subscribe_start.elapsed().as_millis(),
    ));
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "subscribe_done".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
            ("client_connection_id", client_connection_id.to_string()),
            ("mcp_register_ms", mcp_register_ms.to_string()),
            (
                "elapsed_ms",
                subscribe_start.elapsed().as_millis().to_string(),
            ),
        ],
    );

    if subscribe_should_mark_ready(client_session_id, swarm_members).await {
        update_member_status(
            client_session_id,
            "ready",
            None,
            swarm_members,
            swarms_by_id,
            Some(event_history),
            Some(event_counter),
            Some(swarm_event_tx),
        )
        .await;
    }

    // Re-send the current swarm plan so a reconnecting client renders the
    // plan graph immediately instead of waiting for the next plan mutation.
    send_swarm_plan_to_session(client_session_id, swarm_members, swarm_plans).await;

    // Issue #1651: tell a reattaching owner about idle headless workers the
    // last restart stopped, instead of leaving them to be found by polling.
    notify_owner_of_unrestored_idle_workers(
        client_session_id,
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

    // Tell the client which session it is bound to. Local clients learn this
    // from their own launch state, but a remote client (gateway/WebSocket) has
    // no other source, and without it a dropped connection cannot reattach:
    // the next Subscribe carries no `target_session_id`, so the server hands
    // it a brand-new session and the in-flight turn becomes unreachable.
    send_event_to_targets(
        [client_event_tx],
        ServerEvent::SessionId {
            session_id: client_session_id.to_string(),
        },
    );
    send_event_to_targets([client_event_tx], ServerEvent::Done { id });
    prewarm_idle_agent(agent);
}
