//! Purpose: Authenticate the peer and initialize one connection after lightweight controls.
//! Invariants: Peer authentication precedes stream splitting. The first stateful request keeps its admission reservation through registration and reaches cleanup on failure.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_startup.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/account_startup.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
//! ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
//! ├── crates/jcode-app-core/src/server/client_state.rs
//! ├── crates/jcode-app-core/src/server/client_subscribe_context.rs
//! ├── crates/jcode-app-core/src/server/client_writer.rs
//! ├── crates/jcode-app-core/src/server/session_metadata.rs
//! ├── crates/jcode-app-core/src/stream_batching.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/mcp/mod.rs
//! ├── crates/jcode-base/src/runtime_activity.rs
//! ├── crates/jcode-base/src/runtime_memory_log.rs
//! ├── crates/jcode-base/src/session.rs
//! └── external: tokio [runtime]
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "client lifecycle wiring spans sessions, swarm state, file state, channels, debug, and runtime coordination"
)]
pub(in crate::server) async fn handle_client(
    stream: Stream,
    sessions: SessionAgents,
    _global_event_tx: broadcast::Sender<ServerEvent>,
    provider_template: Arc<dyn Provider>,
    _global_is_processing: Arc<RwLock<bool>>,
    global_session_id: Arc<RwLock<String>>,
    client_count: Arc<RwLock<usize>>,
    client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    shared_context: Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_plans: Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: Arc<RwLock<HashMap<String, String>>>,
    file_touch: FileTouchService,
    channel_subscriptions: ChannelSubscriptions,
    channel_subscriptions_by_session: ChannelSubscriptions,
    client_debug_state: Arc<RwLock<ClientDebugState>>,
    client_debug_response_tx: broadcast::Sender<(u64, String)>,
    event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: broadcast::Sender<SwarmEvent>,
    server_name: String,
    server_icon: String,
    mcp_pool: Arc<crate::mcp::SharedMcpPool>,
    shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    soft_interrupt_queues: SessionInterruptQueues,
    await_members_runtime: AwaitMembersRuntime,
    swarm_mutation_runtime: SwarmMutationRuntime,
) -> Result<()> {
    let handler_start = Instant::now();
    let metadata_peer = session_metadata::MetadataPeer::authenticate(&stream);
    let (reader, writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let writer = Arc::new(Mutex::new(writer));
    let mut line = String::new();
    let client_connection_id = id::new_id("conn");
    let mut startup_receipt = None;
    let control_context = || LightweightControlContext {
        sessions: &sessions,
        global_session_id: &global_session_id,
        provider_template: &provider_template,
        swarm_members: &swarm_members,
        swarms_by_id: &swarms_by_id,
        shared_context: &shared_context,
        swarm_plans: &swarm_plans,
        swarm_coordinators: &swarm_coordinators,
        file_touch: &file_touch,
        channel_subscriptions: &channel_subscriptions,
        channel_subscriptions_by_session: &channel_subscriptions_by_session,
        client_connections: &client_connections,
        event_history: &event_history,
        event_counter: &event_counter,
        swarm_event_tx: &swarm_event_tx,
        mcp_pool: &mcp_pool,
        soft_interrupt_queues: &soft_interrupt_queues,
        await_members_runtime: &await_members_runtime,
        swarm_mutation_runtime: &swarm_mutation_runtime,
    };
    let mut initial_request = loop {
        line.clear();
        let n = match reader.read_line(&mut line).await {
            Ok(n) => n,
            Err(error) => {
                crate::logging::error(&format!(
                    "Client read error before initialization: {}",
                    error
                ));
                return Ok(());
            }
        };
        if n == 0 {
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        match decode_request(&line) {
            Ok(request) => {
                if crate::server::account_startup::is_capture(&request) {
                    crate::server::account_startup::receive(
                        &request,
                        &sessions,
                        &writer,
                        &mut startup_receipt,
                    )
                    .await?;
                    continue;
                }
                if !request.is_lightweight_control_request() {
                    crate::logging::info(&format!(
                        "[TIMING] handle_client initial request read: bytes={}, handler_to_read={}ms",
                        line.len(),
                        handler_start.elapsed().as_millis()
                    ));
                }
                if request.is_lightweight_control_request() {
                    let keep_connection_open = matches!(
                        request,
                        Request::Ping { .. } | Request::NotifyAuthChanged { .. }
                    );
                    handle_lightweight_control_request(
                        request,
                        Arc::clone(&writer),
                        control_context(),
                    )
                    .await?;
                    // Native SSH probes daemon capability before sending its
                    // Subscribe on this same stream. Ping must not consume the
                    // connection, unlike the other one-shot control requests.
                    // The harness bridge may forward an auth-change notice
                    // before its client attaches, so that must not close the
                    // connection either. `jcode login` just hangs up after Done.
                    if keep_connection_open {
                        continue;
                    }
                    return Ok(());
                }
                break request;
            }
            Err(error) => {
                write_direct_event(
                    &writer,
                    &ServerEvent::Error {
                        id: 0,
                        message: format!("Invalid request: {}", error),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                )
                .await?;
            }
        }
    };
    let startup_accounts = match crate::server::account_startup::prepare(
        startup_receipt,
        &mut initial_request,
        &client_connection_id,
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(error) => {
            write_direct_event(
                &writer,
                &ServerEvent::Error {
                    id: initial_request.id(),
                    message: error.to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            )
            .await?;
            return Ok(());
        }
    };
    let supports_turn_identity = matches!(
        &initial_request,
        Request::Subscribe {
            supports_turn_identity: true,
            ..
        }
    );
    let initialization_activity = Some(crate::runtime_activity::global().try_enter()?);
    let initial_working_dir =
        match resolve_target_subscribe_working_dir(&mut initial_request, &sessions, &swarm_members)
            .await
            .and_then(|()| initial_subscribe_working_dir(&initial_request))
        {
            Ok(working_dir) => working_dir,
            Err(message) => {
                write_direct_event(
                    &writer,
                    &ServerEvent::Error {
                        id: initial_request.id(),
                        message,
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                )
                .await?;
                return Ok(());
            }
        };
    let active_terminal_env = initial_subscribe_terminal_env(&initial_request);
    let (processing_done_tx, processing_done_rx) =
        mpsc::unbounded_channel::<ProcessingCompletion>();
    let mcp_control_slots = Arc::new(tokio::sync::Semaphore::new(32));
    // Older clients reject unknown account events without an explicit opt-in.
    let supports_session_accounts = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let client_start = std::time::Instant::now();
    // Restored sessions keep their own model; choosing a pool route would serialize reloads.
    let live_only = matches!(
        &initial_request,
        Request::Subscribe {
            require_live: true,
            ..
        }
    );
    let resumes_existing_session = match &initial_request {
        Request::Subscribe {
            target_session_id: Some(target),
            ..
        } => live_only || crate::session::session_exists(target),
        _ => false,
    };
    let provider = if resumes_existing_session {
        provider_template.fork()
    } else {
        provider_template.fork_for_new_session()
    };
    let provider_fork_ms = client_start.elapsed().as_millis();
    let t0 = std::time::Instant::now();
    let registry = Registry::new(provider.clone()).await;
    let registry_ms = t0.elapsed().as_millis();
    let swarm_enabled = crate::config::config().features.swarm;
    let t0 = std::time::Instant::now();
    let mut new_agent = with_client_terminal_env(active_terminal_env.clone(), async {
        crate::server::run_blocking_io(|| {
            Agent::new_provisional_with_initial_working_dir(
                Arc::clone(&provider),
                registry.clone(),
                Some(&initial_working_dir),
            )
        })
    })
    .await;
    let agent_new_ms = t0.elapsed().as_millis();
    new_agent.set_memory_enabled(crate::config::config().features.memory);
    let prewarm_start = std::time::Instant::now();
    // Resume replaces this placeholder, so warming its provider would delay attachment.
    let resuming_existing_session = matches!(
        &initial_request,
        Request::Subscribe {
            target_session_id: Some(_),
            ..
        }
    );
    if !resuming_existing_session {
        new_agent.prewarm_provider_idle().await;
    }
    let prewarm_ms = prewarm_start.elapsed().as_millis();
    crate::logging::info(&format!(
        "[TIMING] handle_client setup: provider_fork={provider_fork_ms}ms, registry={registry_ms}ms, agent_new={agent_new_ms}ms, prewarm={prewarm_ms}ms, total={}ms",
        client_start.elapsed().as_millis()
    ));
    let client_session_id = new_agent.session_id().to_string();
    let friendly_name = new_agent.session_short_name().map(|s| s.to_string());
    let connected_at = Instant::now();
    let (disconnect_tx, disconnect_rx) = mpsc::unbounded_channel::<()>();
    {
        let mut connections = client_connections.write().await;
        connections.insert(
            client_connection_id.clone(),
            ClientConnectionInfo {
                client_id: client_connection_id.clone(),
                session_id: client_session_id.clone(),
                client_instance_id: None,
                debug_client_id: None,
                connected_at,
                last_seen: connected_at,
                is_processing: false,
                current_tool_name: None,
                terminal_env: active_terminal_env.clone(),
                supports_user_response: false,
                ask_user_tx: None,
                disconnect_tx: disconnect_tx.clone(),
            },
        );
    }
    {
        let mut current = global_session_id.write().await;
        if current.is_empty() || *current != client_session_id {
            *current = client_session_id.clone();
        }
    }
    // Capture controls before wrapping the Agent so busy turns can still be interrupted.
    let session_control = SessionControlHandle::new(
        client_session_id.clone(),
        new_agent.soft_interrupt_queue(),
        new_agent.background_tool_signal(),
        new_agent.graceful_shutdown_signal(),
    )
    .with_provider(new_agent.provider_handle());
    // Shutdown must signal busy Agents without taking their mutexes.
    {
        let mut signals = shutdown_signals.write().await;
        signals.insert(
            client_session_id.clone(),
            session_control.stop_current_turn_signal(),
        );
    }
    register_session_interrupt_queue(
        &soft_interrupt_queues,
        &client_session_id,
        new_agent.soft_interrupt_queue(),
    )
    .await;
    let agent_provider = new_agent.provider_handle();
    let agent = Arc::new(Mutex::new(new_agent));
    crate::server::client_state::register_agent_provider(&agent, agent_provider);
    sessions
        .register_new(client_session_id.clone(), Arc::clone(&agent))
        .await?;
    crate::runtime_memory_log::emit_event(
        crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
            "session_created",
            "new_live_session_attached",
        )
        .with_session_id(client_session_id.clone())
        .force_attribution(),
    );
    let _sdk_connection_guard = tool::sdk::ConnectionGuard(client_connection_id.clone());
    let _focus_guard = crate::stream_batching::ConnectionFocusGuard(client_connection_id.clone());
    let (client_event_tx, client_event_rx) = tokio::sync::mpsc::unbounded_channel::<ServerEvent>();

    let event_handle = tokio::spawn(events::forward_events(
        client_event_rx,
        Arc::clone(&writer),
        client_connection_id.clone(),
        Arc::clone(&client_connections),
        Arc::clone(&sessions),
        Arc::clone(&supports_session_accounts),
        supports_turn_identity,
    ));
    // Subscribe writes SessionId directly so it cannot arrive after History.
    // This connection receives the active client debug commands.
    let (debug_cmd_tx, debug_cmd_rx) = mpsc::unbounded_channel::<(u64, String)>();
    let client_debug_id = id::new_id("client");
    {
        let mut debug_state = client_debug_state.write().await;
        debug_state.register(client_debug_id.clone(), debug_cmd_tx);
    }
    {
        let mut connections = client_connections.write().await;
        if let Some(info) = connections.get_mut(&client_connection_id) {
            info.debug_client_id = Some(client_debug_id.clone());
        }
    }
    let stdin_responses: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let ask_user_responses: AskUserResponses = Arc::new(Mutex::new(HashMap::new()));
    // Subscribe opts into questions, including those from another attached client's turn.
    let supports_ask_user = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Set by SetToolApproval: the session this client approves tool calls for.
    let tool_approvals: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<bool>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    // Forward model updates that arrive after the initial History.
    let bus_rx = Bus::global().subscribe();
    let (stdin_req_tx, stdin_req_rx) =
        tokio::sync::mpsc::unbounded_channel::<tool::ClientInputRequest>();
    {
        let mut agent_guard = agent.lock().await;
        agent_guard.set_stdin_request_tx(stdin_req_tx.clone());
    }
    let stdin_forwarder = tokio::spawn(forward_client_input(
        stdin_req_rx,
        client_event_tx.clone(),
        stdin_responses.clone(),
        ask_user_responses.clone(),
        supports_ask_user.clone(),
        tool_approvals.clone(),
    ));
    let mut connection = Connection {
        control: control_context(),
        client_count,
        client_debug_state,
        client_debug_response_tx,
        server_name,
        server_icon,
        shutdown_signals,
        metadata_peer,
        reader,
        writer,
        client_connection_id,
        client_debug_id,
        startup_accounts,
        cli_accounts: None,
        initialization_activity,
        agent,
        provider,
        registry,
        session_control,
        client_session_id,
        friendly_name,
        current_client_instance_id: None,
        connection_client_name: None,
        active_terminal_env,
        client_subscribed: false,
        provisional_session: true,
        client_selfdev: false,
        swarm_enabled,
        continue_on_disconnect: false,
        supports_turn_identity,
        supports_pdf_panels: false,
        supports_session_accounts,
        supports_server_failover: false,
        account_retry: Default::default(),
        live_only,
        supports_ask_user,
        recent_history_messages: None,
        client_is_processing: false,
        processing_message_id: None,
        processing_session_id: None,
        processing_task: None,
        processing_done_tx,
        processing_done_rx,
        mcp_control_slots,
        client_event_tx,
        disconnect_rx,
        debug_cmd_rx,
        bus_rx,
        last_available_models_snapshot: None,
        model_catalog_retry: ModelCatalogRetry::default(),
        model_usage_updates_enabled: false,
        last_pushed_todos: None,
        stdin_req_tx,
        stdin_responses,
        ask_user_responses,
        tool_approvals,
        tool_approval_session: None,
        tool_approval_setup: None,
        event_handle,
        stdin_forwarder,
    };

    let result = connection.serve(initial_request, line).await;
    crate::server::account_startup::disconnected(&connection.startup_accounts);
    crate::server::account_startup::disconnected(&connection.cli_accounts);
    drop(_sdk_connection_guard);
    connection.disconnect(result).await
}
