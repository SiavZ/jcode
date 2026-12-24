// Purpose: Exercise checkpoint creation, conflicting edits, restore and undo with a streaming provider.
// Invariants: Compare conversation history and on-disk files after each requested rewind mode.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/checkpoint_tool_tests.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_assistant_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_assistant_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! Rewind acceptance path through the daemon socket and real file editing tools.
use super::*;
use crate::protocol::RewindMode;
use crate::session::Session;
use serde_json::json;

#[path = "client_checkpoint_assistant_tests.rs"]
mod assistant_targets;

#[path = "checkpoint_tool_tests.rs"]
mod tools;
#[derive(Clone, Default)]
struct RewindEditingProvider(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait]
impl Provider for RewindEditingProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = self.0.fetch_add(1, Ordering::SeqCst);
        let events = if call.is_multiple_of(2) {
            vec![
                StreamEvent::ToolUseStart {
                    id: format!("rewind-write-{call}"),
                    name: "write".into(),
                },
                StreamEvent::ToolInputDelta(
                    json!({
                        "file_path": "tracked.txt",
                        "content": if call == 0 { "version one\n" } else { "version two\n" },
                        "intent": "Edit the rewind test fixture",
                    })
                    .to_string(),
                ),
                StreamEvent::ToolUseEnd,
                StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                },
            ]
        } else {
            vec![
                StreamEvent::TextDelta("File updated.".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }

    fn name(&self) -> &str {
        "rewind-acceptance"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// The intent a daemon leaves for a turn its exit cut.
fn persist_shutdown_intent(session_id: &str) {
    use crate::server::reload_recovery::{
        ReloadRecoveryRole, persist_intent, shutdown::SHUTDOWN_REASON,
    };
    let directive = crate::protocol::ReloadRecoverySnapshot {
        reconnect_notice: None,
        continuation_message: "continue the cut turn".into(),
        ..Default::default()
    };
    persist_intent(
        "shutdown-1",
        session_id,
        ReloadRecoveryRole::InterruptedPeer,
        directive,
        SHUTDOWN_REASON,
    )
    .unwrap();
}

async fn send_checkpoint_request(
    writer: &mut crate::transport::WriteHalf,
    request: serde_json::Value,
) {
    writer
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
}

async fn checkpoint_event(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    predicate: impl Fn(&ServerEvent) -> bool,
) -> ServerEvent {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let mut line = String::new();
            assert!(
                reader.read_line(&mut line).await.unwrap() > 0,
                "socket closed before expected rewind event"
            );
            let event: ServerEvent = serde_json::from_str(&line).unwrap();
            if predicate(&event) {
                return event;
            }
        }
    })
    .await
    .expect("rewind socket event timeout")
}

#[tokio::test]
async fn checkpoint_socket_restores_files_and_conversation_and_rejects_conflicts() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let work = std::fs::canonicalize(home._home.path()).unwrap();
    let file = work.join("tracked.txt");
    std::fs::write(&file, "original uncommitted work\n").unwrap();
    let unrelated = work.join("unrelated.txt");
    std::fs::write(&unrelated, "leave this alone\n").unwrap();
    let provider: Arc<dyn Provider> = Arc::new(RewindEditingProvider::default());
    let sessions: SessionAgents = Arc::new(crate::server::session_manager::SessionManager::new());
    let connections = Arc::new(RwLock::new(HashMap::new()));
    let members = Arc::new(RwLock::new(HashMap::new()));
    let (_, client_stream, server_task) = {
        let (server_stream, client_stream) = crate::transport::Stream::pair().unwrap();
        let (global_events, _) = broadcast::channel(8);
        let (debug_responses, _) = broadcast::channel(8);
        let (swarm_events, _) = broadcast::channel(8);
        let task = tokio::spawn(handle_client(
            server_stream,
            sessions.clone(),
            global_events,
            provider,
            Arc::new(RwLock::new(false)),
            Arc::new(RwLock::new(String::new())),
            Arc::new(RwLock::new(0usize)),
            connections.clone(),
            members.clone(),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(HashMap::new())),
            FileTouchService::new(),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(ClientDebugState::default())),
            debug_responses,
            Arc::new(RwLock::new(std::collections::VecDeque::new())),
            Arc::new(std::sync::atomic::AtomicU64::new(0)),
            swarm_events,
            "rewind-test".into(),
            "test".into(),
            Arc::new(crate::mcp::SharedMcpPool::from_default_config()),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(HashMap::new())),
            AwaitMembersRuntime::default(),
            SwarmMutationRuntime::default(),
        ));
        ((), client_stream, task)
    };
    let (reader, mut writer) = client_stream.into_split();
    let mut reader = BufReader::new(reader);
    send_checkpoint_request(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":work}),
    )
    .await;
    checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::Done { id: 1 })
    })
    .await;
    let session_id = sessions.read().await.keys().next().unwrap().clone();

    for (id, prompt, expected) in [
        (2, "first checkpoint", "version one\n"),
        (3, "second checkpoint", "version two\n"),
    ] {
        send_checkpoint_request(
            &mut writer,
            json!({"type":"message","id":id,"content":prompt,"images":[["image/png","iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aXioAAAAASUVORK5CYII="]]}),
        )
        .await;
        checkpoint_event(
            &mut reader,
            |event| matches!(event, ServerEvent::Done { id: done } if *done == id),
        )
        .await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), expected);
    }

    send_checkpoint_request(
        &mut writer,
        json!({"type":"list_rewind_checkpoints","id":4}),
    )
    .await;
    let ServerEvent::RewindCheckpoints {
        checkpoints,
        session_id: listed_session,
        ..
    } = checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::RewindCheckpoints { id: 4, .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(listed_session, session_id);
    assert_eq!(checkpoints.len(), 4);
    let (peer_tx, mut peer_rx) = mpsc::unbounded_channel();
    members
        .write()
        .await
        .get_mut(&session_id)
        .unwrap()
        .event_txs
        .insert("rewind-peer".into(), peer_tx);
    assistant_targets::restore_and_undo(&mut reader, &mut writer, &session_id, &checkpoints, &file)
        .await;
    let mut replaced = 0;
    while let Ok(event) = peer_rx.try_recv() {
        if matches!(event, ServerEvent::ConversationReplaced { .. }) {
            replaced += 1;
        }
    }
    assert_eq!(
        replaced, 2,
        "conversation-only restore and its legacy undo must notify peers"
    );
    let first = checkpoints
        .iter()
        .find(|point| point.prompt == "first checkpoint")
        .unwrap();
    let second = checkpoints
        .iter()
        .find(|point| point.prompt == "second checkpoint")
        .unwrap();
    assert!(second.can_restore_files);

    // Reject a competing attachment before touching either the files or history.
    for connection in connections.write().await.values_mut() {
        connection.is_processing = true;
    }
    send_checkpoint_request(
        &mut writer,
        json!({"type":"rewind_checkpoint","id":5,"checkpoint_id":second.id,"mode":"files_only"}),
    )
    .await;
    let error = checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::Error { id: 5, .. })
    })
    .await;
    assert!(matches!(error, ServerEvent::Error { message, .. } if message.contains("busy")));
    for connection in connections.write().await.values_mut() {
        connection.is_processing = false;
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "version two\n");

    let _held_resume = crate::server::usage_limit_resume::register_pending_resume(&session_id);
    persist_shutdown_intent(&session_id);
    send_checkpoint_request(
        &mut writer,
        json!({"type":"rewind_checkpoint","id":6,"checkpoint_id":second.id,"mode":"files_only"}),
    )
    .await;
    let ServerEvent::RewindComplete { result, .. } = checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::RewindComplete { id: 6, .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(result.mode, RewindMode::FilesOnly);
    assert!(
        result.images.is_empty(),
        "files-only must preserve the current composer"
    );
    assert_eq!(result.removed_messages, 0);
    assert_eq!(result.restored_files, 1);
    assert!(
        crate::server::usage_limit_resume::has_pending_resume(&session_id),
        "files-only keeps the held conversation"
    );
    assert!(crate::server::reload_recovery::has_pending_for_session(
        &session_id
    ));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "version one\n");

    while let Ok(event) = peer_rx.try_recv() {
        assert!(
            !matches!(event, ServerEvent::ConversationReplaced { .. }),
            "files-only restore must leave peer conversation state alone"
        );
    }

    // External edits must not be overwritten by either half of a combined restore.
    std::fs::write(&file, "concurrent human edit\n").unwrap();
    send_checkpoint_request(&mut writer, json!({"type":"rewind_checkpoint","id":7,"checkpoint_id":first.id,"mode":"conversation_and_files"})).await;
    checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::Error { id: 7, .. })
    })
    .await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "concurrent human edit\n"
    );
    send_checkpoint_request(
        &mut writer,
        json!({"type":"list_rewind_checkpoints","id":8}),
    )
    .await;
    let ServerEvent::RewindCheckpoints {
        checkpoints: after_conflict,
        ..
    } = checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::RewindCheckpoints { id: 8, .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(
        after_conflict.len(),
        4,
        "failed file restore must keep the conversation"
    );
    std::fs::write(&file, "version one\n").unwrap();

    send_checkpoint_request(&mut writer, json!({"type":"rewind_checkpoint","id":9,"checkpoint_id":first.id,"mode":"conversation_and_files"})).await;
    // History must precede completion so the client can refill its input safely.
    let event = checkpoint_event(&mut reader, |event| {
        matches!(
            event,
            ServerEvent::History { .. }
                | ServerEvent::RewindComplete { id: 9, .. }
                | ServerEvent::Error { id: 9, .. }
        )
    })
    .await;
    assert!(
        matches!(
            event,
            ServerEvent::History {
                reload_recovery: None,
                ..
            }
        ),
        "replacement history precedes completion and continues no removed turn: {event:?}"
    );
    let ServerEvent::RewindComplete { result, .. } = checkpoint_event(&mut reader, |event| {
        matches!(event, ServerEvent::RewindComplete { id: 9, .. })
    })
    .await
    else {
        unreachable!()
    };
    assert_eq!(result.prompt, "first checkpoint");
    assert_eq!(result.images, vec![("image/png".into(), "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aXioAAAAASUVORK5CYII=".into())]);
    assert!(
        !crate::server::usage_limit_resume::has_pending_resume(&session_id),
        "removed turns must never auto-resume"
    );
    assert!(
        crate::server::reload_recovery::recovery_turns::replay(
            &session_id,
            "continue the cut turn"
        )
        .unwrap()
        .is_some(),
        "a continuation from an older History is a replay"
    );
    assert!(result.removed_messages >= 2);
    assert_eq!(result.restored_files, 1);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "original uncommitted work\n"
    );
    assert_eq!(
        std::fs::read_to_string(&unrelated).unwrap(),
        "leave this alone\n"
    );

    let mut replaced = 0;
    while let Ok(event) = peer_rx.try_recv() {
        if let ServerEvent::ConversationReplaced { session_id: owner } = event {
            assert_eq!(owner, session_id);
            replaced += 1;
        }
    }
    assert_eq!(
        replaced, 1,
        "another attachment must learn the conversation was replaced"
    );

    // Already-consumed IDs cannot accidentally target a new turn at the same index.
    for (id, mode) in [(10, "conversation_only"), (11, "files_only")] {
        send_checkpoint_request(
            &mut writer,
            json!({"type":"rewind_checkpoint","id":id,"checkpoint_id":second.id,"mode":mode}),
        )
        .await;
        checkpoint_event(&mut reader, |event| {
            matches!(event, ServerEvent::Error { id: response_id, .. } if *response_id == id)
        }).await;
    }
    send_checkpoint_request(
        &mut writer,
        json!({"type":"list_rewind_checkpoints","id":12}),
    )
    .await;
    let ServerEvent::RewindCheckpoints { checkpoints, .. } =
        checkpoint_event(&mut reader, |event| {
            matches!(event, ServerEvent::RewindCheckpoints { id: 12, .. })
        })
        .await
    else {
        unreachable!()
    };
    assert!(
        checkpoints.is_empty(),
        "consumed checkpoints must leave the picker"
    );
    drop(peer_rx);
    sessions.clear_for_test().await;
    drop(writer);
    drop(reader);
    tokio::time::timeout(Duration::from_secs(5), server_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
