// Purpose: Exercise checkpoint discovery and completion on a remote session with little local history.
// Invariants: Request server checkpoints even with an empty transcript and show the undo hint after refresh.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_rewind.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_remote_rewind_requests_checkpoints_even_when_local_session_transcript_is_empty() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.note_server_capabilities(&["rewind_checkpoints".into()]);

    app.is_remote = true;
    app.remote_session_id = Some("rewind-empty-local".to_string());
    app.session.messages.clear();
    app.push_display_message(DisplayMessage::user("hello"));
    app.push_display_message(DisplayMessage::assistant("hi\nthere"));

    app.input = "/rewind".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("/rewind should be handled remotely");

    assert!(app.dialog.as_ref().is_some_and(|dialog| dialog.is_rewind()));
    assert!(app.rewind_ui.list_request.is_some());
    assert_eq!(
        app.display_messages().last().unwrap().content,
        "hi
there"
    );
}

#[test]
fn test_remote_rewind_completion_shows_undo_hint_after_history_refresh() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_remote = true;
    app.push_display_message(DisplayMessage::user("hello"));
    app.push_display_message(DisplayMessage::assistant(
        "hi
there",
    ));

    app.input = "/rewind 1".to_string();
    app.cursor_pos = app.input.len();
    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .expect("/rewind N should be sent remotely");

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            messages_base_count: None,
            images_unchanged: false,
            id: 1,
            session_id: "session_rewind_remote".to_string(),
            messages: vec![crate::protocol::HistoryMessage {
                response_stats: None,
                role: "user".to_string(),
                content: "hello".to_string(),
                tool_calls: None,
                tool_data: None,
            }],
            images: vec![],
            provider_name: Some("mock".to_string()),
            provider_model: Some("mock-model".to_string()),
            subagent_model: None,
            gateway_route: None,
            agent_model_overrides: Default::default(),
            autoreview_enabled: None,
            autojudge_enabled: None,
            available_models: vec![],
            available_model_routes: vec![],
            mcp_servers: vec![],
            skills: vec![],
            total_tokens: None,
            token_usage_totals: None,
            all_sessions: vec![],
            client_count: None,
            is_canary: None,
            reload_recovery: None,
            server_version: None,
            server_name: None,
            server_icon: None,
            server_has_update: None,
            was_interrupted: None,
            connection_type: None,
            status_detail: None,
            upstream_provider: None,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: None,
            reasoning_effort: None,
            service_tier: None,
            account_labels: Vec::new(),
            available_service_tiers: None,
            compaction_mode: crate::config::CompactionMode::Reactive,
            activity: None,
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            applets: Default::default(),
        },
        &mut remote,
    );

    let last = app
        .display_messages()
        .last()
        .expect("rewind completion notice");
    assert!(last.content.contains("✓ Rewound to message 1"));
    assert!(last.content.contains("Undo anytime with /rewind undo"));
}
