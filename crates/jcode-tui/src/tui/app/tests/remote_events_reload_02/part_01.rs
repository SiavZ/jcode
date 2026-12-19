// Purpose: Check poke and transfer controls during processing, disconnects and protocol failures.
// Invariants: Defer active turns to the daemon, flush disconnected streams and stop on protocol errors.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
#[test]
fn test_remote_poke_defers_to_daemon_when_turn_is_in_progress() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Continue working".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.is_remote = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);
        app.input = "/poke".to_string();
        app.cursor_pos = app.input.len();

        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .expect("/poke should queue behind the current turn");

        assert!(app.auto_poke_incomplete_todos);
        assert!(app.is_processing);
        assert!(matches!(app.status, ProcessingStatus::Streaming));
        assert_eq!(app.current_message_id, Some(42));
        assert!(app.input().is_empty());
        assert_eq!(
            app.status_notice(),
            Some("Requested remote poke".to_string())
        );
        assert!(app.queued_messages().is_empty());

        crate::todo::save_todos(
            &app.session.id,
            &[
                crate::todo::TodoItem {
                    lane_after: None,
                    lane_owner: None,
                    stage: None,
                    details: None,
                    group: None,
                    id: "todo-1".to_string(),
                    content: "Continue working".to_string(),
                    status: "pending".to_string(),
                    priority: "high".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: None,
                    completion_confidence: None,
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                },
                crate::todo::TodoItem {
                    lane_after: None,
                    lane_owner: None,
                    stage: None,
                    details: None,
                    group: None,
                    id: "todo-2".to_string(),
                    content: "Handle the newly discovered follow-up".to_string(),
                    status: "pending".to_string(),
                    priority: "medium".to_string(),
                    blocked_by: Vec::new(),
                    assigned_to: None,
                    confidence: None,
                    completion_confidence: None,
                    confidence_history: Vec::new(),
                    waiting_reason: None,
                    requires_user_auth: None,
                    waiting_on: Vec::new(),
                },
            ],
        )
        .expect("save updated todos");

        let needs_redraw =
            app.handle_server_event(crate::protocol::ServerEvent::Done { id: 42 }, &mut remote);

        assert!(needs_redraw);
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages().is_empty());
    });
}

#[test]
fn test_remote_ctrl_p_toggles_auto_poke() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        app.is_remote = true;
        assert!(app.auto_poke_incomplete_todos);

        rt.block_on(app.handle_remote_key(KeyCode::Char('p'), KeyModifiers::CONTROL, &mut remote))
            .expect("Ctrl+P should disable poke remotely");
        assert!(
            app.auto_poke_incomplete_todos,
            "wait for daemon acknowledgement"
        );
        assert_eq!(
            app.status_notice(),
            Some("Requested remote poke toggle".into())
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::RuntimeCommandResult {
                id: 1,
                command: "poke".into(),
                data: serde_json::json!({"poke_enabled": false}),
                message: "Auto-poke disabled".into(),
            },
            &mut remote,
        );
        assert!(!app.auto_poke_incomplete_todos);

        rt.block_on(app.handle_remote_key(KeyCode::Char('p'), KeyModifiers::CONTROL, &mut remote))
            .expect("Ctrl+P should enable poke remotely");
        assert!(
            !app.auto_poke_incomplete_todos,
            "wait for daemon acknowledgement"
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::RuntimeCommandResult {
                id: 2,
                command: "poke".into(),
                data: serde_json::json!({"poke_enabled": true}),
                message: "Auto-poke enabled".into(),
            },
            &mut remote,
        );
        assert!(app.auto_poke_incomplete_todos);
    });
}

#[test]
fn test_remote_transfer_queues_pause_when_processing() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        app.is_remote = true;
        app.is_processing = true;

        app.input = "/transfer".to_string();
        app.cursor_pos = app.input.len();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .expect("/transfer should queue while processing");

        assert!(app.pending_transfer_request);
        assert_eq!(app.pending_split_label.as_deref(), Some("Transfer"));
        assert_eq!(
            app.status_notice(),
            Some("Transfer queued after current turn".to_string())
        );
    });
}

#[test]
fn test_remote_interrupted_does_not_schedule_client_poke() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        crate::todo::save_todos(
            &app.session.id,
            &[crate::todo::TodoItem {
                lane_after: None,
                lane_owner: None,
                stage: None,
                details: None,
                group: None,
                id: "todo-1".to_string(),
                content: "Resume after interrupt".to_string(),
                status: "pending".to_string(),
                priority: "high".to_string(),
                blocked_by: Vec::new(),
                assigned_to: None,
                confidence: None,
                completion_confidence: None,
                confidence_history: Vec::new(),
                waiting_reason: None,
                requires_user_auth: None,
                waiting_on: Vec::new(),
            }],
        )
        .expect("save todos");

        app.is_remote = true;
        app.auto_poke_incomplete_todos = true;
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(42);

        let _needs_redraw =
            app.handle_server_event(crate::protocol::ServerEvent::Interrupted, &mut remote);

        // No client continuation was created, so there need not be a redraw.
        assert!(!app.pending_queued_dispatch);
        assert!(app.queued_messages().is_empty());
    });
}

#[path = "observe_tools.rs"]
mod observe_tools;

#[test]
fn test_remote_protocol_error_stops_instead_of_reconnecting() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let backend = ratatui::backend::TestBackend::new(90, 20);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut state = super::remote::RemoteRunState::default();

    app.is_processing = true;
    let (outcome, needs_redraw) = rt
        .block_on(super::remote::handle_remote_event(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            crate::tui::backend::RemoteRead::Disconnected(
                crate::tui::backend::RemoteDisconnectReason::Protocol(
                    "expected value at line 1 column 1".to_string(),
                ),
            ),
        ))
        .expect("protocol error handling should succeed");

    assert!(matches!(outcome, super::remote::RemoteEventOutcome::Quit));
    assert!(needs_redraw);
    assert!(!app.is_processing);
    assert_eq!(state.reconnect_attempts, 0, "must not schedule reconnect");
    assert!(
        app.display_messages().iter().any(|message| {
            message.role == "error"
                && message.content.contains("Stopped reconnecting")
                && message.content.contains("protocol error")
        }),
        "expected visible protocol error guidance"
    );
}

#[path = "interrupt_delivery.rs"]
mod interrupt_delivery;

#[test]
fn test_handle_remote_disconnect_flushes_streaming_text_and_sets_reconnect_state() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.auth_catalog_refresh_pending = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(7);
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "retry me".to_string(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    app.streaming.streaming_text = "partial response being streamed".to_string();

    let mut state = remote::RemoteRunState::default();
    remote::handle_disconnect(&mut app, &mut state, None);

    assert!(!app.is_processing);
    assert!(!app.auth_catalog_refresh_pending);
    assert!(matches!(app.status, ProcessingStatus::Idle));
    assert!(app.current_message_id.is_none());
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.streaming.streaming_text.is_empty());
    assert_eq!(state.disconnect_msg_idx, Some(1));
    assert_eq!(state.reconnect_attempts, 1);
    assert!(state.disconnect_start.is_some());

    let assistant = app
        .display_messages()
        .iter()
        .find(|m| m.role == "assistant")
        .expect("streaming text should have been saved as assistant message");
    assert_eq!(assistant.content, "partial response being streamed");

    let last = app
        .display_messages()
        .last()
        .expect("missing reconnect status message");
    assert_eq!(last.role, "system");
    assert_eq!(last.title.as_deref(), Some("Connection"));
    assert!(last.content.contains("⚡ Connection lost - retrying"));
    assert!(last.content.contains("connection to server dropped"));
    assert!(
        !last.content.contains('\n'),
        "reconnect status should stay on one line: {}",
        last.content
    );
}
