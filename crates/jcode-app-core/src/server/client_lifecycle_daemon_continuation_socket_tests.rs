// Purpose: Run scripted provider turns over paired daemon sockets and transfer an active session to a completed client.
// Invariants: Observe the original turn before takeover and use ordered history requests to detect duplicate terminal events.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery_replays.rs
//! End-to-end continuation coverage through the ordinary daemon socket protocol.
use super::*;
use serde_json::json;
use std::sync::atomic::AtomicUsize;

#[derive(Clone, Default)]
struct ContinuationProvider {
    calls: Arc<AtomicUsize>,
    productive: bool,
    live_wakes: bool,
    failures: &'static [&'static str],
    recovery_input: Arc<std::sync::OnceLock<String>>,
    session: Arc<std::sync::OnceLock<String>>,
    continuation_started: Arc<tokio::sync::Notify>,
    release_continuation: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl Provider for ContinuationProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        if call == 12 {
            crate::todo::save_todos(self.session.get().unwrap(), &[])?;
        }
        if call == 1 && self.failures.is_empty() {
            self.continuation_started.notify_one();
            self.release_continuation.notified().await;
        } else if call == 1 {
            let text = messages
                .iter()
                .flat_map(|message| message.content.iter())
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.recovery_input.set(text).unwrap();
        }
        if let Some(&message) = self.failures.get(call) {
            return Ok(Box::pin(stream::iter([Ok(StreamEvent::Error {
                message: message.into(),
                retry_after_secs: None,
            })])));
        }
        let mut events = Vec::new();
        if self.productive && call > 0 && call.is_multiple_of(2) {
            let id = format!("read-{call}");
            events.extend([
                Ok(StreamEvent::ToolUseStart {
                    id: id.clone(),
                    name: "read".into(),
                }),
                Ok(StreamEvent::ToolInputDelta("{}".into())),
                Ok(StreamEvent::ToolUseEnd),
                Ok(StreamEvent::ToolResult {
                    tool_use_id: id,
                    content: "ok".into(),
                    is_error: false,
                }),
            ]);
        }
        events.extend([
            Ok(StreamEvent::TextDelta(format!("model turn {}", call + 1))),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ]);
        Ok(Box::pin(stream::iter(events)))
    }

    fn name(&self) -> &str {
        "daemon-continuation-socket-test"
    }

    fn supports_compaction(&self) -> bool {
        false
    }

    fn is_stale_wake(&self, text: &str) -> bool {
        !self.live_wakes && jcode_message_types::is_provider_wake(text)
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

async fn send(writer: &mut crate::transport::WriteHalf, value: serde_json::Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .unwrap();
}

async fn receive(reader: &mut BufReader<crate::transport::ReadHalf>) -> ServerEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).await.unwrap() > 0);
        serde_json::from_str(&line).unwrap()
    })
    .await
    .expect("daemon socket event timeout")
}

#[tokio::test]
async fn completed_socket_takes_over_active_session_then_starts_idle_interrupt() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    let fixture = super::system_prompt::SystemPromptSocketFixture::with_provider(
        Arc::new(provider.clone()),
        Arc::default(),
    );
    let connect = async || {
        let (task, stream) = fixture.connect();
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        send(
            &mut writer,
            json!({"type":"subscribe","id":1,"working_dir":home._home.path(),
            "supports_turn_identity":true,"continue_on_disconnect":true}),
        )
        .await;
        let session = loop {
            if let ServerEvent::SessionId { session_id } = receive(&mut reader).await {
                break session_id;
            }
        };
        while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 1 }) {}
        (task, reader, writer, session)
    };
    let (task, mut reader, mut writer, a) = connect().await;
    send(
        &mut writer,
        json!({"type":"message","id":2,"content":"finish A"}),
    )
    .await;
    while !matches!(
        turn_payload(receive(&mut reader).await),
        ServerEvent::Done { id: 2 }
    ) {}

    let (owner, mut peer, mut peer_writer, b) = connect().await;
    assert_ne!(a, b);
    send(&mut peer_writer, json!({"type":"persist_session","id":3})).await;
    while !matches!(receive(&mut peer).await, ServerEvent::Done { id: 3 }) {}
    send(
        &mut peer_writer,
        json!({"type":"message","id":4,"content":"hold B"}),
    )
    .await;
    // The old owner must have observed TurnStarted before transferring its busy flag.
    while !matches!(receive(&mut peer).await, ServerEvent::TurnStarted { .. }) {}
    tokio::time::timeout(
        Duration::from_secs(10),
        provider.continuation_started.notified(),
    )
    .await
    .unwrap();
    send(
        &mut writer,
        json!({"type":"resume_session","id":5,"session_id":b,
        "allow_session_takeover":true,"client_has_local_history":true}),
    )
    .await;
    while !matches!(receive(&mut reader).await, ServerEvent::Done { id: 5 }) {}
    provider.release_continuation.notify_one();
    while !matches!(receive(&mut reader).await, ServerEvent::TurnEvent { event, .. }
        if matches!(*event, ServerEvent::Done { id: 4 }))
    {}
    tokio::time::timeout(Duration::from_secs(10), owner)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    send(
        &mut writer,
        json!({"type":"soft_interrupt","id":6,"content":"idle B"}),
    )
    .await;
    while !matches!(receive(&mut reader).await, ServerEvent::SoftInterruptInjected { content, point, .. }
        if content == "idle B" && point == "turn_start")
    {}
    while !matches!(
        turn_payload(receive(&mut reader).await),
        ServerEvent::Done { id: 6 }
    ) {}
    assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
    task.abort();
    let _ = task.await;
}

type TestConnection = (
    tokio::task::JoinHandle<Result<()>>,
    BufReader<crate::transport::ReadHalf>,
    crate::transport::WriteHalf,
);

fn daemon_connections(
    provider: ContinuationProvider,
    sessions: SessionAgents,
) -> impl Fn() -> TestConnection {
    daemon_connections_with_state(provider, sessions, Default::default(), Default::default())
}

fn daemon_connections_with_state(
    provider: ContinuationProvider,
    sessions: SessionAgents,
    client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> impl Fn() -> TestConnection {
    let global_session_id = Arc::new(RwLock::new(String::new()));
    let client_count = Arc::new(RwLock::new(0usize));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let shared_context = Arc::new(RwLock::new(HashMap::new()));
    let swarm_plans = Arc::new(RwLock::new(HashMap::new()));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::new()));
    let file_touch = FileTouchService::new();
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions_by_session = Arc::new(RwLock::new(HashMap::new()));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let (debug_response_tx, _) = broadcast::channel(8);
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (global_event_tx, _) = broadcast::channel(8);
    let global_is_processing = Arc::new(RwLock::new(false));
    let shutdown_signals = Arc::new(RwLock::new(HashMap::new()));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let mcp_pool = Arc::new(crate::mcp::SharedMcpPool::from_default_config());
    move || {
        let (server, client) = crate::transport::Stream::pair().unwrap();
        let task = tokio::spawn(handle_client(
            server,
            sessions.clone(),
            global_event_tx.clone(),
            Arc::new(provider.clone()),
            global_is_processing.clone(),
            global_session_id.clone(),
            client_count.clone(),
            client_connections.clone(),
            swarm_members.clone(),
            swarms_by_id.clone(),
            shared_context.clone(),
            swarm_plans.clone(),
            swarm_coordinators.clone(),
            file_touch.clone(),
            channel_subscriptions.clone(),
            channel_subscriptions_by_session.clone(),
            client_debug_state.clone(),
            debug_response_tx.clone(),
            event_history.clone(),
            event_counter.clone(),
            swarm_event_tx.clone(),
            "jcode-test".into(),
            "test".into(),
            mcp_pool.clone(),
            shutdown_signals.clone(),
            soft_interrupt_queues.clone(),
            AwaitMembersRuntime::default(),
            SwarmMutationRuntime::default(),
        ));
        let (reader, writer) = client.into_split();
        (task, BufReader::new(reader), writer)
    }
}

fn connect_fresh() -> TestConnection {
    let sessions = Arc::new(crate::server::SessionManager::new());
    daemon_connections(Default::default(), sessions)()
}

async fn receive_session_id(reader: &mut BufReader<crate::transport::ReadHalf>) -> String {
    loop {
        match receive(reader).await {
            ServerEvent::SessionId { session_id } => return session_id,
            ServerEvent::Error { message, .. } => panic!("unexpected error: {message}"),
            _ => {}
        }
    }
}

async fn disable_auto_poke(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    writer: &mut crate::transport::WriteHalf,
) {
    send(
        writer,
        json!({"type":"runtime_command","id":11,"command":"poke","args":["off"]}),
    )
    .await;
    loop {
        match receive(reader).await {
            ServerEvent::RuntimeCommandResult { id: 11, data, .. } => {
                assert_eq!(data["poke_enabled"], false);
                return;
            }
            ServerEvent::Error { message, .. } => panic!("/poke off rejected: {message}"),
            _ => {}
        }
    }
}

async fn history_after_terminal(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    writer: &mut crate::transport::WriteHalf,
) -> Vec<crate::protocol::HistoryMessage> {
    // An ordered protocol barrier detects queued duplicate terminals without
    // relying on a sleep or racing the daemon's final event publication.
    send(writer, json!({"type":"get_history","id":3})).await;
    loop {
        let event = receive(reader).await;
        match event {
            ServerEvent::History {
                id: 3, messages, ..
            } => return messages,
            ServerEvent::Done { id: 2 }
            | ServerEvent::Error { .. }
            | ServerEvent::SoftInterruptInjected { .. }
            | ServerEvent::TextDelta { .. } => panic!("unexpected event after terminal: {event:?}"),
            _ => {}
        }
    }
}
#[path = "client_lifecycle_tests/continuations.rs"]
mod continuations;
#[path = "client_lifecycle_tests/reattach.rs"]
mod reattach;
#[path = "client_lifecycle_tests/shutdown_recovery.rs"]
mod shutdown_recovery;
