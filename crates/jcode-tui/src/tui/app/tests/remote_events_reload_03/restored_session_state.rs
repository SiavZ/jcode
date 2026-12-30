// Purpose: Check restored panels, active processing and swarm updates against saved history.
// Invariants: A swarm status update cannot overwrite newer session history on disk.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/restored_session_state.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_server_event_history_restores_side_panel_snapshot() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let side_panel = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("plan".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "plan".to_string(),
            title: "Plan".to_string(),
            file_path: "/tmp/plan.md".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "# Plan\n```mermaid\nflowchart LR\nA-->B\n```".to_string(),
            updated_at_ms: 1,
        }],
    };

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            id: 1,
            session_id: "ses_side_panel_history".to_string(),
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
            server_version: None,
            server_name: None,
            server_icon: None,
            server_has_update: None,
            was_interrupted: None,
            reload_recovery: None,
            connection_type: Some("websocket".to_string()),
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
            side_panel: side_panel.clone(),
            applets: Default::default(),
        },
        &mut remote,
    );

    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("plan"));
    assert_eq!(app.side_panel.pages.len(), 1);
    assert_eq!(
        app.side_panel
            .focused_page()
            .map(|page| page.title.as_str()),
        Some("Plan")
    );
}

#[test]
fn test_handle_server_event_history_restores_active_resume_processing_state() {
    let _guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(Some("ses_resume_active".to_string()));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let needs_redraw = app.handle_server_event(
        crate::protocol::ServerEvent::History {
            id: 1,
            session_id: "ses_resume_active".to_string(),
            messages: vec![],
            messages_base_count: None,
            images_unchanged: false,
            images: vec![],
            provider_name: Some("openai".to_string()),
            provider_model: Some("gpt-5.4".to_string()),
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
            server_version: None,
            server_name: None,
            server_icon: None,
            server_has_update: None,
            was_interrupted: None,
            reload_recovery: None,
            connection_type: Some("websocket".to_string()),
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
            activity: Some(crate::protocol::SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: Some("batch".to_string()),
            }),
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            applets: Default::default(),
        },
        &mut remote,
    );

    assert!(
        needs_redraw,
        "resumed session history must redraw immediately"
    );
    assert!(app.is_processing());
    assert!(app.processing_started.is_some());
    assert!(app.time_since_activity().is_some());
    assert!(matches!(app.status, ProcessingStatus::RunningTool(ref name) if name == "batch"));
}

#[test]
fn test_handle_server_event_side_panel_state_updates_snapshot() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.side_panel = crate::side_panel::SidePanelSnapshot {
        focus_revision: 0,
        focused_page_id: Some("old".to_string()),
        pages: vec![crate::side_panel::SidePanelPage {
            id: "old".to_string(),
            title: "Old".to_string(),
            file_path: "/tmp/old.md".to_string(),
            format: crate::side_panel::SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: crate::side_panel::SidePanelPageSource::Managed,
            content: "old".to_string(),
            updated_at_ms: 1,
        }],
    };
    app.diff_pane_scroll = 7;

    app.handle_server_event(
        crate::protocol::ServerEvent::SidePanelState {
            snapshot: crate::side_panel::SidePanelSnapshot {
                focus_revision: 0,
                focused_page_id: Some("new".to_string()),
                pages: vec![crate::side_panel::SidePanelPage {
                    id: "new".to_string(),
                    title: "New".to_string(),
                    file_path: "/tmp/new.md".to_string(),
                    format: crate::side_panel::SidePanelPageFormat::Markdown,
                    pdf_data: None,
                    source: crate::side_panel::SidePanelPageSource::Managed,
                    content: "# New".to_string(),
                    updated_at_ms: 2,
                }],
            },
        },
        &mut remote,
    );

    assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("new"));
    assert_eq!(app.side_panel.pages.len(), 1);
    assert_eq!(app.diff_pane_scroll, 0);
}

#[test]
fn test_remote_swarm_status_does_not_clobber_newer_session_history_on_disk() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let session_id = "session_remote_preserve_history";
    let mut session = crate::session::Session::create_with_id(
        session_id.to_string(),
        None,
        Some("remote preserve history".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "older on-disk message".to_string(),
            cache_control: None,
        }],
    );
    session.save().expect("save initial session");

    let mut app = App::new_for_remote(Some(session_id.to_string()));
    app.remote_session_id = Some(session_id.to_string());
    app.swarm_enabled = true;

    // Simulate the shared server advancing the authoritative session file after the
    // remote client already loaded its shadow copy.
    let mut fresher = crate::session::Session::load(session_id).expect("load fresher session");
    fresher.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "newer server-side message".to_string(),
            cache_control: None,
        }],
    );
    fresher.save().expect("save fresher session");

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::SwarmStatus { members: vec![] },
        &mut remote,
    );

    let persisted = crate::session::Session::load(session_id).expect("reload persisted session");
    assert_eq!(
        persisted.messages.len(),
        2,
        "remote UI persistence should not roll back newer server-written messages"
    );
    let last_text = persisted
        .messages
        .last()
        .and_then(|msg| {
            msg.content.iter().find_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
        })
        .expect("last message text");
    assert_eq!(last_text, "newer server-side message");

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
