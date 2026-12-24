// Purpose: Exercise isolated communication and authentication requests and transport of provider retry delays.
// Invariants: Avoid forking the provider for lightweight requests, apply standalone auth changes and preserve retry seconds.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_task.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_services.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/soft_interrupt_dispatch.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/stream_coalescing.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests_additional_tests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs

#[tokio::test]
async fn lightweight_comm_request_skips_full_session_initialization() {
    let (server_stream, client_stream) = crate::transport::Stream::pair().expect("socket pair");
    let forked = Arc::new(AtomicBool::new(false));
    let provider_template: Arc<dyn Provider> = Arc::new(PanicOnForkProvider {
        forked: Arc::clone(&forked),
    });

    let sessions: SessionAgents =
        Arc::new(crate::server::SessionManager::from_agents(HashMap::new()));
    let global_session_id = Arc::new(RwLock::new(String::new()));
    let client_count = Arc::new(RwLock::new(0usize));
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let shared_context = Arc::new(RwLock::new(HashMap::new()));
    let swarm_plans = Arc::new(RwLock::new(HashMap::new()));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::new()));
    let file_touch = FileTouchService::new();
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions_by_session = Arc::new(RwLock::new(HashMap::new()));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let (_debug_response_tx, _) = broadcast::channel(8);
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (_global_event_tx, _) = broadcast::channel(8);
    let global_is_processing = Arc::new(RwLock::new(false));
    let shutdown_signals = Arc::new(RwLock::new(HashMap::new()));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let mcp_pool = Arc::new(crate::mcp::SharedMcpPool::from_default_config());

    let server_task = tokio::spawn(handle_client(
        server_stream,
        Arc::clone(&sessions),
        _global_event_tx,
        provider_template,
        global_is_processing,
        global_session_id,
        client_count,
        Arc::clone(&client_connections),
        swarm_members,
        swarms_by_id,
        shared_context,
        swarm_plans,
        swarm_coordinators,
        file_touch,
        channel_subscriptions,
        channel_subscriptions_by_session,
        client_debug_state,
        _debug_response_tx,
        event_history,
        event_counter,
        swarm_event_tx,
        "jcode-test".to_string(),
        "🧪".to_string(),
        mcp_pool,
        shutdown_signals,
        soft_interrupt_queues,
        AwaitMembersRuntime::default(),
        SwarmMutationRuntime::default(),
    ));

    let (client_reader, mut client_writer) = client_stream.into_split();
    let mut client_reader = BufReader::new(client_reader);
    let request = Request::CommList {
        id: 7,
        session_id: "not-in-swarm".to_string(),
    };
    let payload = serde_json::to_string(&request).expect("serialize request") + "\n";
    client_writer
        .write_all(payload.as_bytes())
        .await
        .expect("write request");

    let mut line = String::new();
    client_reader
        .read_line(&mut line)
        .await
        .expect("read ack bytes");
    let ack = decode_request_or_event(&line);
    assert!(matches!(ack, ServerEvent::Ack { id: 7 }));

    line.clear();
    client_reader
        .read_line(&mut line)
        .await
        .expect("read terminal response");
    let response = decode_request_or_event(&line);
    match response {
        ServerEvent::Error { id, message, .. } => {
            assert_eq!(id, 7);
            assert!(message.contains("Not in a swarm"));
        }
        other => panic!("expected error response, got {other:?}"),
    }

    line.clear();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), client_reader.read_line(&mut line))
            .await
            .expect("non-Ping lightweight command must close its one-shot connection")
            .expect("read EOF"),
        0,
    );
    drop(client_writer);
    server_task
        .await
        .expect("server task join")
        .expect("server task result");

    assert!(
        !forked.load(Ordering::SeqCst),
        "lightweight control request should not fork a provider"
    );
    assert!(
        client_connections.read().await.is_empty(),
        "lightweight control request should not register a live client session"
    );
    assert!(
        sessions.read().await.is_empty(),
        "lightweight control request should not allocate a live agent session"
    );
}

fn decode_request_or_event(line: &str) -> ServerEvent {
    serde_json::from_str(line.trim()).expect("decode server event")
}

#[path = "client_lifecycle_tests/soft_interrupt_dispatch.rs"]
mod soft_interrupt_dispatch;

#[tokio::test]
async fn lone_notify_auth_changed_is_applied_without_subscribe() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("auth sandbox");
    let _runtime = IsolatedRuntimeDir::new();
    let (server_stream, client_stream) = crate::transport::Stream::pair().expect("socket pair");
    let forked = Arc::new(AtomicBool::new(false));
    let provider_template: Arc<dyn Provider> = Arc::new(PanicOnForkProvider {
        forked: Arc::clone(&forked),
    });
    let mut bus_rx = crate::bus::Bus::global().subscribe();

    let sessions: SessionAgents = Arc::new(crate::server::session_manager::SessionManager::new());
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let (global_event_tx, _) = broadcast::channel(8);
    let (debug_response_tx, _) = broadcast::channel(8);
    let (swarm_event_tx, _) = broadcast::channel(8);
    let server_task = tokio::spawn(handle_client(
        server_stream,
        Arc::clone(&sessions),
        global_event_tx,
        provider_template,
        Arc::new(RwLock::new(false)),
        Arc::new(RwLock::new(String::new())),
        Arc::new(RwLock::new(0usize)),
        Arc::clone(&client_connections),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        FileTouchService::new(),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(ClientDebugState::default())),
        debug_response_tx,
        Arc::new(RwLock::new(std::collections::VecDeque::new())),
        Arc::new(std::sync::atomic::AtomicU64::new(0)),
        swarm_event_tx,
        "jcode-test".to_string(),
        "🧪".to_string(),
        Arc::new(crate::mcp::SharedMcpPool::from_default_config()),
        Arc::new(RwLock::new(HashMap::new())),
        Arc::new(RwLock::new(HashMap::new())),
        AwaitMembersRuntime::default(),
        SwarmMutationRuntime::default(),
    ));

    let (client_reader, mut client_writer) = client_stream.into_split();
    let mut client_reader = BufReader::new(client_reader);
    let request = Request::NotifyAuthChanged {
        id: 9,
        provider: Some("claude".to_string()),
        auth: None,
        prefer_strongest: false,
    };
    let payload = serde_json::to_string(&request).expect("serialize request") + "\n";
    client_writer
        .write_all(payload.as_bytes())
        .await
        .expect("write request");

    loop {
        let mut line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(5), client_reader.read_line(&mut line))
            .await
            .expect("reply before timeout")
            .expect("read reply");
        assert!(n > 0, "server hung up without confirming the auth change");
        match decode_request_or_event(&line) {
            ServerEvent::Ack { id: 9 } => {}
            ServerEvent::Done { id: 9 } => break,
            ServerEvent::Error { message, .. } => {
                panic!("lone notify_auth_changed was rejected: {message}")
            }
            other => panic!("unexpected reply {other:?}"),
        }
    }
    // Like `jcode login`, hang up after Done. The server must end cleanly.
    drop(client_writer);
    tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .expect("server ends after the one-shot client hangs up")
        .expect("server task join")
        .expect("server task result");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = tokio::time::timeout(remaining, bus_rx.recv())
            .await
            .expect("CredentialsChanged must reach every client after a one-shot notify");
        if let Ok(crate::bus::BusEvent::CredentialsChanged { .. }) = event {
            break;
        }
    }
    assert!(
        !forked.load(Ordering::SeqCst),
        "one-shot notify must not fork a session provider"
    );
    assert!(client_connections.read().await.is_empty());
    assert!(sessions.read().await.is_empty());
}

/// Fails every request with the Anthropic fail-fast usage-limit error.
struct UsageLimitedStreamProvider;

#[async_trait]
impl Provider for UsageLimitedStreamProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let error = jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
            anyhow::anyhow!(
                "Anthropic API error (429 Too Many Requests): rate_limit_error Usage limit reached for this Claude account; resets in 40m (2026-09-30 13:30 UTC)."
            ),
            Some(Duration::from_secs(40 * 60)),
        );
        Ok(Box::pin(stream::iter(vec![Err(error)])))
    }

    fn name(&self) -> &str {
        "usage-limited"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

/// The client's own turn gets `retry_after_secs` for a usage limit, so it can
/// hold the turn and resend at the reset without parsing the message text.
#[tokio::test]
async fn client_turn_usage_limit_error_carries_retry_after_secs() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let session_id = "session_usage_limit_retry_after";

    let provider: Arc<dyn Provider> = Arc::new(UsageLimitedStreamProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )));
    let (client_tx, mut client_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (processing_done_tx, _processing_done_rx) = mpsc::unbounded_channel();
    let mut client_is_processing = false;
    let mut processing_message_id = None;
    let mut processing_session_id = None;
    let mut processing_task = None;

    start_processing_message(
        &SessionAgents::default(),
        None,
        ProcessingMessage {
            inline_html: false,
            id: 91,
            jarvis_voice: false,
            server_failover: false,
            content: "hello".to_string(),
            images: Vec::new(),
            system_reminder: None,
            active_skill: None,
            typed: None,
        },
        session_id,
        &mut ProcessingState {
            client_is_processing: &mut client_is_processing,
            message_id: &mut processing_message_id,
            session_id: &mut processing_session_id,
            task: &mut processing_task,
        },
        &agent,
        &client_tx,
        &processing_done_tx,
        Vec::new(),
        &SwarmStatusRefs {
            members: &swarm_members,
            swarms_by_id: &swarms_by_id,
            event_history: &event_history,
            event_counter: &event_counter,
            event_tx: &swarm_event_tx,
        },
    )
    .await;

    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), recv_turn_payload(&mut client_rx))
            .await
            .expect("terminal event")
            .expect("channel open");
        if let ServerEvent::Error {
            id,
            message,
            retry_after_secs,
            ..
        } = event
        {
            assert_eq!(id, 91);
            assert!(message.contains("Usage limit reached"), "{message}");
            let secs = retry_after_secs.expect("usage limit must carry retry_after_secs");
            assert!((40 * 60 - 5..=40 * 60).contains(&secs), "{secs}");
            break;
        }
    }
}
#[path = "client_lifecycle_tests/agent_profile.rs"]
mod agent_profile;
#[path = "client_lifecycle_tests/agent_task.rs"]
mod agent_task;
#[path = "client_lifecycle_tests/system_prompt.rs"]
mod system_prompt;

#[path = "client_lifecycle_tests/session_metadata.rs"]
mod session_metadata;
#[path = "client_lifecycle_tests/session_services.rs"]
mod session_services;

#[path = "client_lifecycle_tests/stream_coalescing.rs"]
mod stream_coalescing;

#[path = "client_lifecycle_tests_additional_tests.rs"]
mod additional_identity_transport_negotiation_preserves_legacy_payload_shape;
