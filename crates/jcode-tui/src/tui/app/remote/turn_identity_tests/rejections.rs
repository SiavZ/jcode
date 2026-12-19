// Purpose: Exercise busy sends, idle bootstrap and rejected submissions around remote completion.
// Invariants: Preserve new drafts and running observer state while restoring only rejected work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/turn_identity_tests/rejections.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

#[test]
fn completed_turn_busy_continuation_retries_from_idle_without_another_terminal() {
    for auto_retry in [false, true] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.auto_poke_incomplete_todos = false;
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let mut remote = RemoteConnection::dummy();
        remote.mark_history_loaded();
        start(&mut app, &mut remote, "runtime", 1);
        handle_server_event(
            &mut app,
            scoped("runtime", 1, ServerEvent::Done { id: 1 }),
            &mut remote,
        );
        assert!(!app.is_processing);
        runtime
            .block_on(crate::tui::app::remote::begin_remote_send(
                &mut app,
                &mut remote,
                String::new(),
                vec![],
                true,
                Some("Continue after finalization".into()),
                auto_retry,
                0,
            ))
            .unwrap();
        let rejected = app.current_message_id.unwrap();
        handle_server_event(
            &mut app,
            ServerEvent::Error {
                server_resumes: false,
                id: rejected,
                message: "Already processing a message".into(),
                retry_after_secs: None,
            },
            &mut remote,
        );
        assert!(
            !app.is_processing,
            "completed turn must not be resurrected awaiting another terminal"
        );
        assert!(app.current_message_id.is_none());
        assert!(app.remote_resume_activity.is_none());
        assert!(app.rate_limit_pending_message.is_none());
        assert_eq!(
            app.hidden_queued_system_messages,
            ["Continue after finalization"]
        );
        assert!(app.remote_queue_retry_not_before.is_some());
        app.remote_queue_retry_not_before = Some(Instant::now() + Duration::from_secs(3600));
        runtime.block_on(crate::tui::app::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        runtime.block_on(crate::tui::app::remote::handle_tick(&mut app, &mut remote));
        assert!(
            !app.is_processing,
            "cooldown prevents tight busy-rejection retries"
        );
        assert_eq!(
            app.hidden_queued_system_messages,
            ["Continue after finalization"]
        );
        app.remote_queue_retry_not_before = Some(Instant::now() - Duration::from_millis(1));
        runtime.block_on(crate::tui::app::remote::process_remote_followups(
            &mut app,
            &mut remote,
        ));
        assert!(
            app.is_processing,
            "idle queue dispatch must retry without another old-turn event"
        );
        assert!(app.hidden_queued_system_messages.is_empty());
        assert_eq!(
            app.rate_limit_pending_message
                .as_ref()
                .unwrap()
                .system_reminder
                .as_deref(),
            Some("Continue after finalization")
        );
    }
}

#[test]
fn completed_turn_busy_user_send_restores_prompt_without_overwriting_new_draft() {
    for draft in ["", "new unsent draft"] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.auto_poke_incomplete_todos = false;
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let mut remote = RemoteConnection::dummy();
        remote.mark_history_loaded();
        start(&mut app, &mut remote, "runtime", 1);
        handle_server_event(
            &mut app,
            scoped("runtime", 1, ServerEvent::Done { id: 1 }),
            &mut remote,
        );
        runtime
            .block_on(crate::tui::app::remote::begin_remote_send(
                &mut app,
                &mut remote,
                "rejected user prompt".into(),
                vec![],
                false,
                None,
                false,
                0,
            ))
            .unwrap();
        app.last_submitted_input = Some("rejected user prompt".into());
        app.input = draft.into();
        let rejected = app.current_message_id.unwrap();
        handle_server_event(
            &mut app,
            ServerEvent::Error {
                server_resumes: false,
                id: rejected,
                message: "Already processing a message".into(),
                retry_after_secs: None,
            },
            &mut remote,
        );
        assert!(!app.is_processing);
        assert!(app.current_message_id.is_none());
        assert!(app.remote_resume_activity.is_none());
        assert_eq!(app.input, draft);
        assert_eq!(app.queued_messages, ["rejected user prompt"]);
        assert!(app.hidden_queued_system_messages.is_empty());
    }
}

#[test]
fn idle_bootstrap_settles_observer_after_disconnected_completion() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 1);
    handle_server_event(
        &mut app,
        ServerEvent::TurnState {
            session_id: "session".into(),
            runtime_generation: "runtime".into(),
            latest_turn_id: 1,
            turn_id: None,
        },
        &mut remote,
    );
    assert!(!app.is_processing);
    assert!(app.remote_turn_fence.active.is_none());
    handle_server_event(
        &mut app,
        scoped("runtime", 1, ServerEvent::Done { id: 1 }),
        &mut remote,
    );
    assert!(!app.is_processing);
}

#[test]
fn local_send_rejection_preserves_running_observer_and_restores_prompt() {
    let mut app = create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _guard = runtime.enter();
    let mut remote = RemoteConnection::dummy();
    start(&mut app, &mut remote, "runtime", 1);
    app.replace_streaming_text("external partial".into());
    app.current_message_id = Some(99);
    app.last_submitted_input = Some("rejected local prompt".into());
    app.status = ProcessingStatus::Sending;
    let activity = app.last_stream_activity;
    handle_server_event(
        &mut app,
        ServerEvent::Error {
            server_resumes: false,
            id: 99,
            message: "Already processing a message".into(),
            retry_after_secs: None,
        },
        &mut remote,
    );
    assert!(app.is_processing);
    assert_eq!(app.current_message_id, None);
    assert_eq!(app.streaming_text(), "external partial");
    assert_eq!(app.input, "rejected local prompt");
    assert_eq!(app.last_stream_activity, activity);
    assert_eq!(
        app.remote_turn_fence.active.as_ref(),
        Some(&identity("runtime", 1))
    );
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("Already processing")
    );
    handle_server_event(
        &mut app,
        scoped("runtime", 1, ServerEvent::Done { id: 1 }),
        &mut remote,
    );
    assert!(!app.is_processing);
}

#[test]
fn local_preacceptance_error_and_control_done_settle_without_active_turn() {
    for event in [
        ServerEvent::Error {
            server_resumes: false,
            id: 99,
            message: "Authentication failed".into(),
            retry_after_secs: None,
        },
        ServerEvent::Done { id: 99 },
    ] {
        let mut app = create_test_app();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let mut remote = RemoteConnection::dummy();
        handle_server_event(
            &mut app,
            ServerEvent::TurnState {
                session_id: "session".into(),
                runtime_generation: "runtime".into(),
                latest_turn_id: 0,
                turn_id: None,
            },
            &mut remote,
        );
        app.current_message_id = Some(99);
        app.is_processing = true;
        app.status = ProcessingStatus::Sending;
        handle_server_event(&mut app, event, &mut remote);
        assert!(!app.is_processing);
        assert_eq!(app.current_message_id, None);
    }
}
