// Purpose: Replay reconnect, replacement and paced terminal sequences against the turn fence.
// Invariants: Old generations and unscoped completions must leave a newer scoped turn active.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
use crate::tui::app::tests::create_test_app;
use crate::tui::backend::RemoteConnection;

fn identity(generation: &str, turn_id: u64) -> crate::protocol::TurnIdentity {
    crate::protocol::TurnIdentity {
        runtime_generation: generation.into(),
        turn_id,
    }
}
fn start(app: &mut App, remote: &mut RemoteConnection, generation: &str, turn_id: u64) {
    handle_server_event(
        app,
        ServerEvent::TurnStarted {
            identity: identity(generation, turn_id),
        },
        remote,
    );
}
fn scoped(generation: &str, turn_id: u64, event: ServerEvent) -> ServerEvent {
    ServerEvent::TurnEvent {
        usage_recovery: None,
        identity: identity(generation, turn_id),
        event: Box::new(event),
    }
}

#[path = "turn_identity_tests/rejections.rs"]
mod rejections;
#[test]
fn paced_done_keeps_its_identity_across_reconnect_and_cannot_finish_new_turn() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 1);
    handle_server_event(
        &mut app,
        scoped(
            "runtime",
            1,
            ServerEvent::TextDelta {
                text: "buffered response".into(),
            },
        ),
        &mut remote,
    );
    let event = scoped("runtime", 1, ServerEvent::Done { id: 42 });
    handle_server_event(&mut app, event.clone(), &mut remote);
    assert!(!app.is_processing);
    assert!(app.stream_buffer.is_empty());
    assert_eq!(app.deferred_stream_done_id, None);
    start(&mut app, &mut remote, "runtime", 2);
    handle_server_event(&mut app, event, &mut remote);
    assert!(app.is_processing);
}

#[test]
fn explicit_session_switch_can_revisit_previous_runtime() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    for (session, generation) in [
        ("one", "runtime-one"),
        ("two", "runtime-two"),
        ("one", "runtime-one"),
    ] {
        handle_server_event(
            &mut app,
            ServerEvent::TurnState {
                session_id: session.into(),
                runtime_generation: generation.into(),
                latest_turn_id: 1,
                turn_id: Some(1),
            },
            &mut remote,
        );
        assert_eq!(
            app.remote_turn_fence.active.as_ref(),
            Some(&identity(generation, 1))
        );
    }
}

#[test]
fn only_the_active_turn_can_roll_back_its_draft() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 2);
    let rollback = || ServerEvent::RetryRollback { attempt: 2, max: 3 };
    for event in [rollback(), scoped("runtime", 1, rollback())] {
        assert!(!handle_server_event(&mut app, event, &mut remote));
        assert!(matches!(app.status, ProcessingStatus::Streaming));
    }
    assert!(handle_server_event(
        &mut app,
        scoped("runtime", 2, rollback()),
        &mut remote
    ));
    assert!(matches!(
        app.status,
        ProcessingStatus::Connecting(crate::message::ConnectionPhase::Retrying {
            attempt: 2,
            max: 3
        })
    ));
}

#[test]
fn old_completion_and_error_cannot_idle_newer_external_turn() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 1);
    start(&mut app, &mut remote, "runtime", 2);
    for event in [
        ServerEvent::Done { id: 10 },
        ServerEvent::Error {
            server_resumes: false,
            id: 10,
            message: "old".into(),
            retry_after_secs: None,
        },
    ] {
        assert!(!handle_server_event(
            &mut app,
            scoped("runtime", 1, event),
            &mut remote
        ));
        assert!(app.is_processing);
    }
    // Request IDs are intentionally unrelated to the authoritative turn ID.
    handle_server_event(
        &mut app,
        scoped("runtime", 2, ServerEvent::Done { id: 999 }),
        &mut remote,
    );
    assert!(!app.is_processing);
}

#[test]
fn old_runtime_start_output_and_terminal_rejected_after_bootstrap() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "old", 100);
    handle_server_event(
        &mut app,
        ServerEvent::TurnState {
            session_id: "session".into(),
            runtime_generation: "new".into(),
            latest_turn_id: 1,
            turn_id: Some(1),
        },
        &mut remote,
    );
    start(&mut app, &mut remote, "new", 1);
    start(&mut app, &mut remote, "old", 101);
    handle_server_event(
        &mut app,
        scoped(
            "old",
            100,
            ServerEvent::TextDelta {
                text: "stale".into(),
            },
        ),
        &mut remote,
    );
    handle_server_event(
        &mut app,
        scoped("old", 100, ServerEvent::Done { id: 1 }),
        &mut remote,
    );
    assert!(app.is_processing);
    assert!(app.streaming_text().is_empty());
    assert_eq!(
        app.remote_turn_fence.active.as_ref(),
        Some(&identity("new", 1))
    );
}

#[test]
fn reconnect_same_turn_accepts_current_terminal_but_idle_snapshot_blocks_replay() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 7);
    for _ in 0..2 {
        handle_server_event(
            &mut app,
            ServerEvent::TurnState {
                session_id: "session".into(),
                runtime_generation: "runtime".into(),
                latest_turn_id: 7,
                turn_id: Some(7),
            },
            &mut remote,
        );
    }
    handle_server_event(
        &mut app,
        scoped("runtime", 7, ServerEvent::Done { id: 3 }),
        &mut remote,
    );
    assert!(!app.is_processing);
    handle_server_event(
        &mut app,
        ServerEvent::TurnState {
            session_id: "session".into(),
            runtime_generation: "runtime".into(),
            latest_turn_id: 7,
            turn_id: Some(7),
        },
        &mut remote,
    );
    start(&mut app, &mut remote, "runtime", 7);
    assert!(!app.is_processing);
    assert!(app.remote_turn_fence.active.is_none());
}

#[test]
fn legacy_observer_stream_and_done_still_work() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    handle_server_event(
        &mut app,
        ServerEvent::TextDelta {
            text: "legacy".into(),
        },
        &mut remote,
    );
    assert!(app.is_processing);
    let ops = app.stream_buffer.flush();
    app.apply_stream_ops(ops);
    handle_server_event(&mut app, ServerEvent::Done { id: 42 }, &mut remote);
    assert!(!app.is_processing);
}

#[test]
fn unscoped_terminal_cannot_idle_scoped_observer() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 1);
    handle_server_event(&mut app, ServerEvent::Done { id: 1 }, &mut remote);
    assert!(app.is_processing);
}

/// A stale wake's quiet ending belongs to its own turn, not to the real
/// reply before it, so the overnight scheduler sees an empty turn.
#[test]
fn new_turn_starts_with_fresh_response_output() {
    let mut app = create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    remote.mark_history_loaded();
    start(&mut app, &mut remote, "runtime", 1);
    app.streaming.response_output.text("real reply");
    app.streaming.response_output.finish(Some("end_turn"));
    start(&mut app, &mut remote, "runtime", 2);
    app.streaming
        .response_output
        .finish(Some(crate::message::NO_REPLY_STOP_REASON));
    assert!(app.streaming.response_output.no_reply());
    assert!(!app.streaming.response_output.has_final_response());
}

/// Reconnecting into a turn that started while disconnected (no
/// `TurnStarted` seen) also starts with fresh response output.
#[test]
fn reconnect_into_a_new_turn_starts_with_fresh_response_output() {
    let mut app = create_test_app();
    app.is_remote = true;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    remote.mark_history_loaded();
    start(&mut app, &mut remote, "runtime", 1);
    app.streaming.response_output.text("real reply");
    app.streaming.response_output.finish(Some("end_turn"));
    handle_server_event(
        &mut app,
        ServerEvent::TurnState {
            session_id: "session".into(),
            runtime_generation: "runtime".into(),
            latest_turn_id: 2,
            turn_id: Some(2),
        },
        &mut remote,
    );
    app.streaming
        .response_output
        .finish(Some(crate::message::NO_REPLY_STOP_REASON));
    assert!(app.streaming.response_output.no_reply());
}

#[test]
fn subagent_continue_done_preserves_the_parent_turn_and_send_notice() {
    use crate::protocol::Request;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let _env = crate::storage::lock_test_env();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for scoped in [false, true] {
        let mut app = create_test_app();
        let _guard = runtime.enter();
        let mut remote = RemoteConnection::dummy();
        remote.set_session_id("parent".into());
        let (reader, mut writer) = remote.take_dummy_peer().unwrap().into_split();
        app.is_remote = true;
        app.is_processing = true;
        app.current_message_id = Some(99);
        if scoped {
            start(&mut app, &mut remote, "runtime", 1);
        }

        app.input = "/subagent --continue worker keep going".into();
        let (id, reply) = runtime.block_on(async {
            key_handling::submit_remote_enter_input(&mut app, &mut remote)
                .await
                .unwrap();
            let mut line = String::new();
            let mut reader = BufReader::new(reader);
            tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let Request::CommMessage {
                id,
                to_session,
                message,
                ..
            } = serde_json::from_str(&line).unwrap()
            else {
                panic!("expected worker message: {line}");
            };
            assert_eq!(to_session.as_deref(), Some("worker"));
            assert_eq!(message, "keep going");
            writer
                .write_all(format!("{{\"type\":\"done\",\"id\":{id}}}\n").as_bytes())
                .await
                .unwrap();
            drop(writer);
            (id, remote.next_event().await)
        });
        let RemoteRead::Event(event) = reply else {
            panic!("expected worker acknowledgement");
        };
        assert!(handle_server_event(&mut app, event, &mut remote));
        assert!(!remote.finish_runtime_command(id));
        assert_eq!(
            app.status_notice.as_ref().unwrap().0,
            "Message sent to agent"
        );
        assert_eq!(app.current_message_id, Some(99));
        assert!(app.is_processing);
        assert_eq!(app.remote_turn_fence.active.is_some(), scoped);
    }
}

#[test]
fn failed_local_request_does_not_mask_server_wake_tool_failure() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    let mut app = create_test_app();
    app.is_remote = true;
    app.current_message_id = Some(42);
    let failure = |id| ServerEvent::Error {
        id,
        message: "Provider request failed".into(),
        retry_after_secs: None,
        server_resumes: false,
    };
    start(&mut app, &mut remote, "runtime", 3);
    handle_server_event(&mut app, scoped("runtime", 3, failure(42)), &mut remote);
    assert_eq!(app.current_message_id, None);

    start(&mut app, &mut remote, "runtime", 4);
    handle_server_event(
        &mut app,
        scoped(
            "runtime",
            4,
            ServerEvent::ToolStart {
                id: "call".into(),
                name: "codemode".into(),
            },
        ),
        &mut remote,
    );
    assert!(matches!(app.status, ProcessingStatus::RunningTool(_)));
    handle_server_event(&mut app, scoped("runtime", 4, failure(0)), &mut remote);
    assert!(!app.is_processing);
    assert!(matches!(app.status, ProcessingStatus::Idle));
    assert!(app.streaming_tool_calls.is_empty());
    assert!(app.remote_turn_fence.active.is_none());
}
