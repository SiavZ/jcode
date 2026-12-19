// Purpose: Exercise acknowledgements, matching previews and background or swarm delivery.
// Invariants: Remove only matching previews and render a delivered swarm report once.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/swarm_collapse.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: ratatui [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_server_event_soft_interrupt_injected_system_renders_system_message() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "[Background Task Completed]\nTask: abc123 (bash)".to_string(),
            display_role: Some("system".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    let last = app
        .display_messages()
        .last()
        .expect("missing injected message");
    assert_eq!(last.role, "system");
    assert!(last.content.contains("Background Task Completed"));
}

#[test]
fn test_handle_server_event_ack_removes_only_matching_unacked_soft_interrupt() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.pending_soft_interrupts = vec!["first".to_string(), "second".to_string()];
    app.pending_soft_interrupt_requests =
        vec![(11, "first".to_string()), (22, "second".to_string())];

    app.handle_server_event(crate::protocol::ServerEvent::Ack { id: 11 }, &mut remote);

    assert_eq!(app.pending_soft_interrupts, vec!["first", "second"]);
    assert_eq!(
        app.pending_soft_interrupt_requests,
        vec![(22, "second".to_string())]
    );
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_keeps_other_pending_previews() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.pending_soft_interrupts = vec!["first".to_string(), "second".to_string()];

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "first".to_string(),
            display_role: Some("user".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert_eq!(app.pending_soft_interrupts, vec!["second"]);
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_duplicate_content_keeps_later_pending_copy() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.pending_soft_interrupts = vec!["same".to_string(), "same".to_string()];
    app.pending_soft_interrupt_requests = vec![(11, "same".to_string()), (22, "same".to_string())];

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "same".to_string(),
            display_role: Some("user".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert_eq!(app.pending_soft_interrupts, vec!["same"]);
    assert_eq!(
        app.pending_soft_interrupt_requests,
        vec![(22, "same".to_string())]
    );
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_combined_content_clears_component_previews() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.pending_soft_interrupts = vec!["first".to_string(), "second".to_string()];
    app.pending_soft_interrupt_requests =
        vec![(11, "first".to_string()), (22, "second".to_string())];

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "first\n\nsecond".to_string(),
            display_role: Some("user".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert!(app.pending_soft_interrupts.is_empty());
    assert!(app.pending_soft_interrupt_requests.is_empty());
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_publishes_user_image_previews() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.track_pending_soft_interrupt_with_images(
        11,
        "check this [image 1]".to_string(),
        vec![("image/png".to_string(), "ZmFrZS1pbWFnZQ==".to_string())],
    );

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "check this [image 1]".to_string(),
            display_role: Some("user".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert!(app.pending_soft_interrupts.is_empty());
    assert!(app.pending_soft_interrupt_images.is_empty());
    assert_eq!(app.remote_side_pane_images.len(), 1);
    assert_eq!(app.remote_side_pane_images[0].media_type, "image/png");
    assert_eq!(app.remote_side_pane_images[0].data, "ZmFrZS1pbWFnZQ==");
    assert_eq!(
        app.remote_side_pane_images[0].anchor,
        Some(crate::session::RenderedImageAnchor::UserPrompt { ordinal: 0 })
    );
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_unrelated_content_keeps_pending_previews() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.pending_soft_interrupts = vec!["first".to_string(), "second".to_string()];
    app.pending_soft_interrupt_requests =
        vec![(11, "first".to_string()), (22, "second".to_string())];

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "background task notice".to_string(),
            display_role: Some("system".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert_eq!(app.pending_soft_interrupts, vec!["first", "second"]);
    assert_eq!(
        app.pending_soft_interrupt_requests,
        vec![(11, "first".to_string()), (22, "second".to_string())]
    );
}

#[test]
fn test_handle_server_event_soft_interrupt_injected_background_task_adds_transcript_entry() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: "**Background task** `abc123` · `bash` · ✓ completed · 7.1s · exit 0\n\n```text\nhello\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"abc123\"`".to_string(),
            display_role: Some("background_task".to_string()),
            point: "D".to_string(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );

    assert_eq!(app.display_messages().len(), 1);
    let delivered = &app.display_messages()[0];
    assert_eq!(delivered.role, "background_task");
    assert!(delivered.content.contains("abc123"));
    assert_eq!(
        app.background_task_rows_ref()[0].status,
        crate::tui::BackgroundTaskRowStatus::Completed
    );
}

#[test]
fn test_handle_server_event_notification_background_task_scope_uses_failed_row() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.set_centered(true);
    app.session.short_name = Some("test".to_string());
    app.push_display_message(DisplayMessage::assistant("ordinary transcript content"));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "session_background_task_123".to_string(),
            from_name: Some("background task".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("background_task".to_string()),
                channel: None,
                tldr: None,
            },
            message: "**Background task** `abc123` · `bash` · ✗ failed · 7.1s · exit 1\n\n```text\n[stderr] line one\n[stderr] line two\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"abc123\"`".to_string(),
        },
        &mut remote,
    );

    let backend = ratatui::backend::TestBackend::new(42, 12);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let text = render_and_snap(&app, &mut terminal);

    assert_eq!(app.display_messages().len(), 1);
    assert!(
        !app.display_messages()
            .iter()
            .any(|message| message.role == "background_task")
    );
    let task_rows = app.background_task_rows_ref();
    assert_eq!(task_rows.len(), 1);
    assert_eq!(task_rows[0].task_id, "abc123");
    assert_eq!(task_rows[0].label, "bash");
    assert_eq!(
        task_rows[0].status,
        crate::tui::BackgroundTaskRowStatus::Failed
    );
    // Session task rows are pinned compactly, not duplicated in the overview.
    assert!(
        crate::tui::TuiState::info_widget_data(&app)
            .background_info
            .is_none()
    );
    assert!(
        !text.contains("Background task failed") && !text.contains("[stderr] line one"),
        "unexpected expanded background task card:\n{text}"
    );
}

#[test]
fn swarm_report_renders_on_receipt_and_model_delivery_does_not_duplicate_it() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let report = "Agent cow finished their work and is ready for more.\n\nLane plan:\nPhase 1 · Parser: 1/2 completed\n- [pending] Check docs\n\nFinal response:\nParser tests pass.".to_string();
    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "session_cow_report".into(),
            from_name: Some("cow".into()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("swarm".into()),
                channel: None,
                tldr: None,
            },
            message: report.clone(),
        },
        &mut remote,
    );

    let before = app.display_messages().len();
    let last = app.display_messages().last().unwrap();
    let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&last.content).unwrap();
    assert!(parsed.tldr.contains("Parser 1/2"));
    assert!(parsed.tldr.contains("Parser tests pass."));
    assert!(parsed.body.contains("Check docs"));

    app.handle_server_event(
        crate::protocol::ServerEvent::SoftInterruptInjected {
            content: report,
            display_role: None,
            point: "D".into(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
        &mut remote,
    );
    assert_eq!(app.display_messages().len(), before);
}

#[test]
fn test_swarm_await_notification_inserts_only_compact_summary() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Notification {
            from_session: "swarm".to_string(),
            from_name: Some("swarm await".to_string()),
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("swarm_await".to_string()),
                channel: None,
                tldr: None,
            },
            message: "🐝 **Swarm await finished**\n\nAll members done. All 1 members are done: elephant\n\nMember statuses:\n  ✓ elephant (completed)\n\nRecent outputs:\n\n--- elephant (completed) ---\nCompact card demo finished.\n\nValidation:\nParser tests pass."
                .to_string(),
        },
        &mut remote,
    );

    let last = app
        .display_messages()
        .last()
        .expect("missing compact swarm await summary");
    assert_eq!(last.title.as_deref(), Some("🐝 Swarm await"));
    assert_eq!(last.content, "1/1 matched · 1 completed");
    assert!(!last.content.contains("elephant"));
    assert!(!last.content.contains("Validation"));
}

#[test]
fn test_background_task_markdown_restores_delivery_role_if_role_was_lost() {
    let _render_lock = scroll_render_test_lock();
    let mut app = create_test_app();
    app.set_centered(true);

    app.push_display_message(DisplayMessage::user(
        "**Background task** `594967sj63` · `Run jcode library tests afte` (`bash`) · ✗ failed · 1.0s · exit 124\n\n```text\n\n--- Command timed out after 1000ms ---\n```\n\n_Full output:_ `bg action=\"output\" task_id=\"594967sj63\"`",
    ));

    let backend = ratatui::backend::TestBackend::new(80, 16);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    let text = render_and_snap(&app, &mut terminal);

    assert!(
        text.contains("Run jcode"),
        "delivery entry missing:\n{text}"
    );
    assert_eq!(app.display_messages().len(), 1);
    assert_eq!(app.display_messages()[0].role, "background_task");
    assert_eq!(app.display_user_message_count(), 0);
}
