// Purpose: Compare interrupted history, server recovery instructions and clean reloads.
// Invariants: Respect the server directive and avoid an extra continuation after an uninterrupted turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/recovery_directives.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_server_event_history_with_interruption_queues_continuation() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            messages_base_count: None,
            images_unchanged: false,
            id: 1,
            session_id: "ses_test_123".to_string(),
            messages: vec![crate::protocol::HistoryMessage {
                response_stats: None,
                role: "assistant".to_string(),
                content: "I was working on something".to_string(),
                tool_calls: None,
                tool_data: None,
            }],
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
            was_interrupted: Some(true),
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
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            applets: Default::default(),
        },
        &mut remote,
    );

    assert!(app.display_messages().len() >= 2);
    assert_eq!(app.connection_type.as_deref(), Some("websocket"));
    let system_msg = app
        .display_messages()
        .iter()
        .find(|m| m.role == "system" && m.content.starts_with("Reload complete - continuing"))
        .expect("should have a short reload continuation message");
    assert!(
        system_msg
            .content
            .starts_with("Reload complete - continuing")
    );

    assert!(app.queued_messages().is_empty());
    assert_eq!(app.hidden_queued_system_messages.len(), 1);
    assert!(app.hidden_queued_system_messages[0].contains("interrupted by a server reload"));
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.starts_with("Reload complete - continuing"))
    );
}

#[test]
fn test_handle_server_event_history_uses_server_owned_reload_recovery_directive() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let event = crate::protocol::ServerEvent::History {
        messages_base_count: None,
        images_unchanged: false,
        id: 1,
        session_id: "ses_server_owned_reload".to_string(),
        messages: vec![crate::protocol::HistoryMessage {
            response_stats: None,
            role: "assistant".to_string(),
            content: "Reconnect me from server history".to_string(),
            tool_calls: None,
            tool_data: None,
        }],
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
        reload_recovery: Some(crate::protocol::ReloadRecoverySnapshot {
            reconnect_notice: Some("Reloaded with build srv1234".to_string()),
            continuation_message: "Server-owned reload continuation".to_string(),
            ..Default::default()
        }),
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
        side_panel: crate::side_panel::SidePanelSnapshot::default(),
        applets: Default::default(),
    };

    // F-B6-3: another client already continued the turn, nothing to queue.
    let mut taken = event.clone();
    if let crate::protocol::ServerEvent::History {
        reload_recovery: Some(directive),
        was_interrupted,
        ..
    } = &mut taken
    {
        directive.accepted = true;
        *was_interrupted = Some(true);
    }
    let mut late = create_test_app();
    late.handle_server_event(taken, &mut remote);
    assert!(late.hidden_queued_system_messages.is_empty());

    app.handle_server_event(event.clone(), &mut remote);
    app.handle_server_event(event, &mut remote);

    assert_eq!(app.hidden_queued_system_messages.len(), 1);
    assert_eq!(
        app.hidden_queued_system_messages[0],
        "Server-owned reload continuation"
    );
    assert_eq!(
        app.reload_info
            .iter()
            .filter(|line| line.contains("srv1234"))
            .count(),
        1,
        "duplicate History payloads should not duplicate the visible reload notice"
    );
    assert_eq!(
        app.display_messages()
            .iter()
            .filter(|message| {
                message.role == "system"
                    && message.content.contains("recovery directive was pending")
            })
            .count(),
        1,
        "duplicate History payloads should not duplicate the visible continuation notice"
    );
}

#[test]
fn test_handle_server_event_history_without_interruption_does_not_queue() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            messages_base_count: None,
            images_unchanged: false,
            id: 1,
            session_id: "ses_test_456".to_string(),
            messages: vec![crate::protocol::HistoryMessage {
                response_stats: None,
                role: "assistant".to_string(),
                content: "Normal response".to_string(),
                tool_calls: None,
                tool_data: None,
            }],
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
            connection_type: Some("https/sse".to_string()),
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

    assert!(app.queued_messages().is_empty());
    assert_eq!(app.connection_type.as_deref(), Some("https/sse"));
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("interrupted"))
    );
}

#[test]
fn test_handle_server_event_history_after_reload_reports_no_continuation_needed() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.pending_reload_reconnect_status = Some(PendingReloadReconnectStatus::AwaitingHistory {
        session_id: Some("ses_reload_done".to_string()),
    });

    app.handle_server_event(
        crate::protocol::ServerEvent::History {
            messages_base_count: None,
            images_unchanged: false,
            id: 1,
            session_id: "ses_reload_done".to_string(),
            messages: vec![crate::protocol::HistoryMessage {
                response_stats: None,
                role: "assistant".to_string(),
                content: "Finished before reload".to_string(),
                tool_calls: None,
                tool_data: None,
            }],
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
            was_interrupted: Some(false),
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
            side_panel: crate::side_panel::SidePanelSnapshot::default(),
            applets: Default::default(),
        },
        &mut remote,
    );

    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(app.pending_reload_reconnect_status.is_none());
    assert!(app.display_messages().iter().any(|m| {
        m.role == "system"
            && m.content.contains("no continuation needed")
            && m.content.contains("previous response had already finished")
    }));
}
