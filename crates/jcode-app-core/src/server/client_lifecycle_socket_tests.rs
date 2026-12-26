// Purpose: Negotiate turn identity, todo pushes and tool capabilities over a shared daemon socket fixture.
// Invariants: Filter todo writes by session, reject unsolicited identity bootstrap and update tool availability on repeated Subscribe.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/sdk_callbacks.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/socket_turns.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/tool_approvals.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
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
// crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/sdk_callbacks.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/socket_turns.rs
// └── crates/jcode-app-core/src/server/client_response_capability_tests.rs
use super::*;
use serde_json::json;

#[path = "client_lifecycle_tests/sdk_callbacks.rs"]
mod sdk_callbacks;
#[path = "client_lifecycle_tests/socket_turns.rs"]
mod socket_turns;
#[path = "client_lifecycle_tests/tool_approvals.rs"]
mod tool_approvals;

async fn send(writer: &mut crate::transport::WriteHalf, value: serde_json::Value) {
    writer
        .write_all(format!("{value}\n").as_bytes())
        .await
        .unwrap();
}
async fn until(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    predicate: impl Fn(&ServerEvent) -> bool,
) -> ServerEvent {
    // A new session runs `git status` first, which can take long.
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            let event: ServerEvent = serde_json::from_str(&line).unwrap();
            if predicate(&event) {
                return event;
            }
        }
    })
    .await
    .expect("daemon event timeout")
}

#[derive(Clone, Default)]
pub(super) struct SdkCallbackProvider {
    calls: Arc<std::sync::atomic::AtomicUsize>,
}
#[async_trait]
impl Provider for SdkCallbackProvider {
    async fn complete(
        &self,
        _: &[Message],
        tools: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "read");
        assert_eq!(tools[0].description, "SDK read callback");
        let events = if self.calls.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
            vec![
                StreamEvent::ToolUseStart {
                    id: "model-call".into(),
                    name: "read".into(),
                },
                StreamEvent::ToolInputDelta("{}".into()),
                StreamEvent::ToolUseEnd,
                StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                },
            ]
        } else {
            vec![
                StreamEvent::TextDelta("callback completed".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }
    fn name(&self) -> &str {
        "sdk-callback-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[derive(Clone, Default)]
struct TerminalSocketProvider {
    calls: Arc<std::sync::atomic::AtomicUsize>,
    first_started: Arc<tokio::sync::Notify>,
    finish_first: Arc<tokio::sync::Notify>,
    fail_catalog: Arc<std::sync::atomic::AtomicBool>,
    churn_catalog: Arc<std::sync::atomic::AtomicBool>,
    catalog_revision: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Provider for TerminalSocketProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.first_started.notify_one();
            self.finish_first.notified().await;
        }
        Ok(Box::pin(stream::iter(vec![
            Ok(StreamEvent::TextDelta("completed".into())),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ])))
    }

    fn name(&self) -> &str {
        "terminal-socket-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn available_models_display(&self) -> Vec<String> {
        assert!(
            !self.fail_catalog.load(Ordering::SeqCst),
            "injected catalog worker failure"
        );
        vec![self.model()]
    }

    fn catalog_sharing_identity(&self) -> Option<String> {
        if self.churn_catalog.load(Ordering::SeqCst) {
            self.catalog_revision.fetch_add(1, Ordering::SeqCst);
        }
        Some(format!(
            "terminal-socket/{:p}/{}",
            Arc::as_ptr(&self.calls),
            self.catalog_revision.load(Ordering::SeqCst)
        ))
    }
}

#[tokio::test]
async fn terminal_done_then_immediate_message_socket_dispatches_next_turn() {
    sdk_socket_workflow(false, true, false).await;
}

#[tokio::test]
async fn sdk_socket_configure_list_callback_and_busy_rejection() {
    sdk_socket_workflow(false, false, false).await;
}

#[tokio::test]
async fn user_response_socket_registration_follows_explicit_capability() {
    sdk_socket_workflow(true, false, false).await;
}

#[tokio::test]
async fn scoped_and_legacy_socket_subscribers_receive_compatible_turn_streams() {
    sdk_socket_workflow(false, true, true).await;
}

#[tokio::test]
async fn scoped_cancel_socket_immediately_dispatches_next_prompt() {
    sdk_socket_cancel_workflow(false, true, true, true, false, false).await;
}

#[tokio::test]
async fn idle_soft_interrupt_without_client_id_is_picked_up_before_cancel() {
    sdk_socket_cancel_workflow(false, true, true, true, true, false).await;
}

#[tokio::test]
async fn idle_soft_interrupt_with_client_id_is_visible_to_peer_once() {
    sdk_socket_cancel_workflow(false, true, true, false, true, false).await;
}

#[tokio::test]
async fn catalog_failure_preserves_remote_socket_owner_and_next_turn() {
    sdk_socket_cancel_workflow(false, true, true, false, false, true).await;
}

pub(super) async fn sdk_socket_workflow(
    response_only: bool,
    terminal_race: bool,
    identity_capability: bool,
) {
    sdk_socket_cancel_workflow(
        response_only,
        terminal_race,
        identity_capability,
        false,
        false,
        false,
    )
    .await;
}

async fn sdk_socket_cancel_workflow(
    response_only: bool,
    terminal_race: bool,
    identity_capability: bool,
    cancel_first: bool,
    idle_soft_interrupt: bool,
    catalog_failure: bool,
) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let terminal_provider = TerminalSocketProvider::default();
    let provider_template: Arc<dyn Provider> = if terminal_race {
        Arc::new(terminal_provider.clone())
    } else {
        Arc::new(SdkCallbackProvider::default())
    };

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

    let connect = || {
        let (server_stream, client_stream) = crate::transport::Stream::pair().expect("socket pair");
        let server_task = tokio::spawn(handle_client(
            server_stream,
            Arc::clone(&sessions),
            _global_event_tx.clone(),
            provider_template.clone(),
            global_is_processing.clone(),
            global_session_id.clone(),
            client_count.clone(),
            Arc::clone(&client_connections),
            swarm_members.clone(),
            swarms_by_id.clone(),
            shared_context.clone(),
            swarm_plans.clone(),
            swarm_coordinators.clone(),
            file_touch.clone(),
            channel_subscriptions.clone(),
            channel_subscriptions_by_session.clone(),
            client_debug_state.clone(),
            _debug_response_tx.clone(),
            event_history.clone(),
            event_counter.clone(),
            swarm_event_tx.clone(),
            "jcode-test".to_string(),
            "🧪".to_string(),
            mcp_pool.clone(),
            shutdown_signals.clone(),
            soft_interrupt_queues.clone(),
            AwaitMembersRuntime::default(),
            SwarmMutationRuntime::default(),
        ));
        (server_task, client_stream)
    };
    let (server_task, client_stream) = connect();

    let (client_reader, mut client_writer) = client_stream.into_split();
    let mut client_reader = BufReader::new(client_reader);

    send(
        &mut client_writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path(),"supports_turn_identity":identity_capability}),
    )
    .await;
    until(&mut client_reader, |e| {
        matches!(e, ServerEvent::Done { id: 1 })
    })
    .await;
    send(&mut client_writer, json!({"type":"get_history","id":99})).await;
    let saw_bootstrap = std::cell::Cell::new(false);
    until(&mut client_reader, |e| {
        if matches!(e, ServerEvent::TurnState { .. }) {
            saw_bootstrap.set(true);
        }
        matches!(e, ServerEvent::History { id: 99, .. })
    })
    .await;
    assert_eq!(
        saw_bootstrap.get(),
        identity_capability,
        "bootstrap must be negotiated"
    );
    {
        // A stored todo change reaches the attached client without a
        // `get_todos` request, and tells it that polling is unnecessary.
        let session_id = sessions.read().await.keys().next().unwrap().clone();
        let todos: Vec<crate::todo::TodoItem> = serde_json::from_value(json!([
            {"id":"pushed","content":"Pushed without a poll","priority":"high","status":"in_progress"}
        ]))
        .unwrap();
        crate::todo::save_todos(&session_id, &todos).unwrap();
        let pushed = until(&mut client_reader, |event| {
            matches!(event, ServerEvent::Todos { .. })
        })
        .await;
        assert!(
            matches!(&pushed, ServerEvent::Todos { session_id: id, payload, pushes: true }
                if *id == session_id && payload.contains("Pushed without a poll")),
            "unexpected todo push: {pushed:?}"
        );
        // Another session's write must not reach this client. Bus events are
        // delivered in order, so a leaked push would arrive before the push
        // for the write to this session that follows it.
        crate::todo::save_todos("some-other-session", &todos).unwrap();
        let second: Vec<crate::todo::TodoItem> = serde_json::from_value(json!([
            {"id":"pushed","content":"Second push","priority":"high","status":"completed"}
        ]))
        .unwrap();
        crate::todo::save_todos(&session_id, &second).unwrap();
        let next = until(&mut client_reader, |event| {
            matches!(event, ServerEvent::Todos { .. })
        })
        .await;
        assert!(
            matches!(&next, ServerEvent::Todos { session_id: id, payload, .. }
                if *id == session_id && payload.contains("Second push")),
            "expected only this session's second write, got: {next:?}"
        );
    }
    {
        // A forwarded wake that no turn here can adopt (this provider has no
        // self-started turns) ends without reaching the model.
        let wake = format!("{} (wake gone)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        send(
            &mut client_writer,
            json!({"type":"message","id":90,"content":wake}),
        )
        .await;
        until(&mut client_reader, |e| {
            matches!(e, ServerEvent::Done { id: 90 })
        })
        .await;
        assert_eq!(terminal_provider.calls.load(Ordering::SeqCst), 0);
    }
    if catalog_failure {
        socket_turns::exercise_catalog_failure(
            &mut client_reader,
            &mut client_writer,
            &sessions,
            &client_connections,
            &terminal_provider,
        )
        .await;
    }
    if identity_capability || terminal_race {
        return socket_turns::exercise_turns(
            server_task,
            client_reader,
            client_writer,
            &sessions,
            connect,
            &terminal_provider,
            identity_capability,
            cancel_first,
            idle_soft_interrupt,
        )
        .await;
    }
    if response_only {
        // Exercise actual Desktop/TUI Subscribe snapshots, including disabling
        // the tool again on a repeated subscription rather than retaining it.
        for (index, capability) in [false, true, false].into_iter().enumerate() {
            let id = 100 + index as u64 * 2;
            send(
                &mut client_writer,
                json!({
                    "type": "subscribe",
                    "id": id,
                    "working_dir": home._home.path(),
                    "supports_pdf_panels": true,
                    "supports_user_response": capability,
                }),
            )
            .await;
            until(
                &mut client_reader,
                |e| matches!(e, ServerEvent::Done { id: done } if *done == id),
            )
            .await;
            send(&mut client_writer, json!({"type":"list_tools","id":id + 1})).await;
            let ServerEvent::Tools { tools, .. } = until(
                &mut client_reader,
                |e| matches!(e, ServerEvent::Tools { id: listed, .. } if *listed == id + 1),
            )
            .await
            else {
                panic!("expected tool list")
            };
            assert_eq!(tools.iter().any(|t| t.name == "user_response"), capability);
        }
        // This test exercises catalog gating, not the 30-second retention of
        // idle unsaved sessions. Remove the isolated fixture before detaching.
        sessions.clear_for_test().await;
        drop(client_writer);
        drop(client_reader);
        tokio::time::timeout(Duration::from_secs(5), server_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        return;
    }
    sdk_callbacks::exercise_callbacks(
        server_task,
        client_reader,
        client_writer,
        &sessions,
        connect,
        &home,
        &provider_template,
        &client_connections,
        identity_capability,
        terminal_race,
    )
    .await;
}

/// A replacement prompt the daemon rejects (an unknown skill) still drains
/// what the cancelled retry left queued, after letting go of its guard.
#[path = "client_lifecycle_wake_tests.rs"]
mod wake_tests;
