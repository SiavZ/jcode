// Purpose: Check bus failures, transcript delivery, session lifecycle and missing history metadata.
// Invariants: Clear failed refreshes and avoid carrying connection details into a different session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/history_previews.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/interrupted_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/remote_live_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/token_usage_streaming.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
#[test]
fn test_remote_bus_productivity_failure_clears_refresh_state() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut remote = rt.block_on(async { crate::tui::backend::RemoteConnection::dummy() });
    app.productivity_refreshing = true;
    let session_id = app.session.id.clone();

    let handled = rt.block_on(crate::tui::app::remote::handle_bus_event(
        &mut app,
        &mut remote,
        Ok(crate::bus::BusEvent::ProductivityReportReady(
            crate::bus::ProductivityReportReady {
                session_id,
                result: Err("generation failed".to_string()),
            },
        )),
    ));

    assert!(handled);
    assert!(!app.productivity_refreshing);
    assert_eq!(
        app.status_notice
            .as_ref()
            .map(|(notice, _)| notice.as_str()),
        Some("Productivity report failed")
    );
    assert!(
        app.display_messages()
            .last()
            .is_some_and(|message| message.content.contains("generation failed"))
    );
}

#[test]
fn test_handle_server_event_transcript_send_prefixes_user_message() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::Transcript {
            text: "dictated hello".to_string(),
            mode: crate::protocol::TranscriptMode::Send,
        },
        &mut remote,
    );

    let last = app
        .display_messages()
        .last()
        .expect("user message displayed");
    assert_eq!(last.role, "user");
    assert_eq!(last.content, "[transcription] dictated hello");
    assert!(app.messages.is_empty());
    assert!(matches!(
        app.session.messages.last().and_then(|message| message.content.last()),
        Some(crate::message::ContentBlock::Text { text, .. }) if text == "[transcription] dictated hello"
    ));
    assert!(
        app.pending_turn,
        "local transcript send should use normal submit path"
    );
}

#[test]
fn test_handle_server_event_session_close_requested_quits_client() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let redraw = app.handle_server_event(
        crate::protocol::ServerEvent::SessionCloseRequested {
            reason: "Stopped by coordinator coord".to_string(),
        },
        &mut remote,
    );

    assert!(redraw);
    assert!(app.should_quit);
    let last = app
        .display_messages()
        .last()
        .expect("close message displayed");
    assert!(
        last.content
            .contains("Session close requested by coordinator")
    );
}

#[test]
fn test_handle_server_event_session_renamed_updates_remote_title() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    app.remote_session_id = Some("session_remote_rename".to_string());
    app.session.title = Some("Generated title".to_string());

    let redraw = app.handle_server_event(
        crate::protocol::ServerEvent::SessionRenamed {
            session_id: "session_remote_rename".to_string(),
            title: Some("Release planning".to_string()),
            display_title: "Release planning".to_string(),
        },
        &mut remote,
    );

    assert!(redraw);
    assert_eq!(
        app.session.custom_title.as_deref(),
        Some("Release planning")
    );
    assert_eq!(app.session.display_title(), Some("Release planning"));
    assert!(app.display_messages().iter().any(|message| {
        message
            .content
            .contains("Renamed session to Release planning")
    }));
}

#[test]
fn test_handle_server_event_history_clears_connection_type_on_session_change_when_missing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.remote_session_id = Some("session_old".to_string());
    app.connection_type = Some("websocket".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            id: 1,
            session_id: "session_new".to_string(),
            messages: vec![],
            messages_base_count: None,
            images_unchanged: false,
            images: vec![],
            provider_name: Some("claude".to_string()),
            provider_model: Some("claude-sonnet-4-20250514".to_string()),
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

    assert_eq!(app.remote_session_id.as_deref(), Some("session_new"));
    assert_eq!(app.connection_type, None);
}

#[test]
fn test_handle_server_event_history_preserves_connection_type_for_same_session_when_missing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.remote_session_id = Some("session_same".to_string());
    app.connection_type = Some("websocket".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            id: 1,
            session_id: "session_same".to_string(),
            messages: vec![],
            messages_base_count: None,
            images_unchanged: false,
            images: vec![],
            provider_name: Some("claude".to_string()),
            provider_model: Some("claude-sonnet-4-20250514".to_string()),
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

    assert_eq!(app.remote_session_id.as_deref(), Some("session_same"));
    assert_eq!(app.connection_type.as_deref(), Some("websocket"));
}

#[test]
fn test_handle_server_event_history_preserves_reasoning_effort_for_same_session_when_missing() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.remote_session_id = Some("session_same".to_string());
    app.remote_reasoning_effort = Some("medium".to_string());

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            id: 1,
            session_id: "session_same".to_string(),
            messages: vec![],
            messages_base_count: None,
            images_unchanged: false,
            images: vec![],
            provider_name: Some("anthropic".to_string()),
            provider_model: Some("claude-opus-4-1".to_string()),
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

    assert_eq!(app.remote_reasoning_effort.as_deref(), Some("medium"));
}

#[path = "history_previews.rs"]
mod history_previews;

#[path = "interrupted_followups.rs"]
mod interrupted_followups;

#[path = "post_connect_recovery.rs"]
mod post_connect_recovery;

include!("token_usage_streaming.rs");

#[path = "remote_live_status.rs"]
mod remote_live_status;

#[path = "part_01_additional_tests.rs"]
mod additional_test_local_bus_dictation_completion_ignores_other_session;
