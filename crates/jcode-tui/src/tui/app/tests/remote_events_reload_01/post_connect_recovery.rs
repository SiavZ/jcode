// Purpose: Check reload markers, history ownership and startup notices during connection setup.
// Invariants: Defer recovery to server history and run recovery before queued user follow-ups.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/post_connect_recovery.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/startup_notice.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: ratatui [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_handle_post_connect_marker_without_reload_context_does_not_queue_selfdev_continuation() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let mut app = create_test_app();
    // This fixture exercises marker recovery, not client binary replacement.
    // Concurrent release builds must not turn the reconnect into a re-exec.
    app.client_binary_mtime =
        Some(std::time::SystemTime::now() + std::time::Duration::from_secs(3600));
    assert!(!app.has_newer_binary());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _enter = rt.enter();
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let session_id = "session_marker_only";
    let jcode_dir = crate::storage::jcode_dir().expect("jcode dir");
    std::fs::write(
        jcode_dir.join(format!("client-reload-pending-{}", session_id)),
        "Reloaded with build test123\n",
    )
    .expect("write client reload marker");

    let mut state = super::super::remote::RemoteRunState {
        reconnect_attempts: 1,
        ..Default::default()
    };

    rt.block_on(super::super::remote::handle_post_connect(
        &mut app,
        &mut terminal,
        &mut remote,
        &mut state,
        Some(session_id),
    ))
    .expect("post connect should succeed");

    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.starts_with("Reload complete - continuing")),
        "marker-only reconnect should not queue selfdev continuation"
    );
    assert!(app.reload_info.is_empty());
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("✓ Reconnected successfully.")),
        "routine reconnect success should stay out of the transcript"
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_handle_post_connect_defers_reload_followup_to_server_history_payload() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let session_id = "session_hidden_reload_followup";
    crate::tool::selfdev::ReloadContext {
        task_context: Some("Investigate queued prompt delivery after reload".to_string()),
        version_before: "old-build".to_string(),
        version_after: "new-build".to_string(),
        session_id: session_id.to_string(),
        timestamp: "2026-03-26T00:00:00Z".to_string(),
    }
    .save()
    .expect("save reload context");

    let mut app = create_test_app();
    // Keep this history-recovery fixture independent of release builds on disk.
    app.client_binary_mtime =
        Some(std::time::SystemTime::now() + std::time::Duration::from_secs(3600));
    assert!(!app.has_newer_binary());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _enter = rt.enter();
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let mut state = super::super::remote::RemoteRunState {
        reconnect_attempts: 1,
        ..Default::default()
    };

    let outcome = rt
        .block_on(super::super::remote::handle_post_connect(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            Some(session_id),
        ))
        .expect("post connect should succeed");

    assert!(matches!(
        outcome,
        super::super::remote::PostConnectOutcome::Ready
    ));
    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(!app.is_processing);
    assert!(matches!(app.status, ProcessingStatus::Idle));
    assert!(app.current_message_id.is_none());
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.reload_info.is_empty());

    cleanup_reload_context_file(session_id);
    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_handle_post_connect_clears_deferred_dispatch_before_reload_followup() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let session_id = "session_reload_deferred_dispatch";
    crate::tool::selfdev::ReloadContext {
        task_context: Some(
            "Verify deferred dispatch does not block reload continuation".to_string(),
        ),
        version_before: "old-build".to_string(),
        version_after: "new-build".to_string(),
        session_id: session_id.to_string(),
        timestamp: "2026-04-15T00:00:00Z".to_string(),
    }
    .save()
    .expect("save reload context");

    let mut app = create_test_app();
    // Exercise queued continuation dispatch without taking the binary-reload arm.
    app.client_binary_mtime =
        Some(std::time::SystemTime::now() + std::time::Duration::from_secs(3600));
    assert!(!app.has_newer_binary());
    app.pending_queued_dispatch = true;
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _enter = rt.enter();
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let mut state = super::super::remote::RemoteRunState {
        reconnect_attempts: 1,
        ..Default::default()
    };

    let outcome = rt
        .block_on(super::super::remote::handle_post_connect(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            Some(session_id),
        ))
        .expect("post connect should succeed");

    assert!(matches!(
        outcome,
        super::super::remote::PostConnectOutcome::Ready
    ));
    assert!(
        !app.pending_queued_dispatch,
        "post-connect should clear deferred dispatch before sending reload continuation"
    );
    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(
        app.is_processing,
        "reload continuation should still dispatch"
    );
    assert!(matches!(app.status, ProcessingStatus::Sending));
    assert!(app.current_message_id.is_some());

    cleanup_reload_context_file(session_id);
    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_handle_post_connect_requests_client_reload_after_server_reload_even_without_newer_binary() {
    use std::time::{Duration, SystemTime};

    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("create temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp_home.path());

    let mut app = create_test_app();
    app.client_binary_mtime = Some(SystemTime::now() + Duration::from_secs(3600));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _enter = rt.enter();
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).expect("failed to create terminal");
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.remote_session_id = Some("session_reload_after_reconnect".to_string());

    let mut state = super::super::remote::RemoteRunState {
        reconnect_attempts: 1,
        server_reload_in_progress: true,
        ..Default::default()
    };

    let outcome = rt
        .block_on(super::super::remote::handle_post_connect(
            &mut app,
            &mut terminal,
            &mut remote,
            &mut state,
            Some("session_reload_after_reconnect"),
        ))
        .expect("post connect should succeed");

    assert!(matches!(
        outcome,
        super::super::remote::PostConnectOutcome::Quit
    ));
    assert_eq!(
        app.reload_requested.as_deref(),
        Some("session_reload_after_reconnect")
    );
    assert!(app.should_quit);

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn test_pending_startup_notice_survives_history_bootstrap_for_fresh_session() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // A fresh client has no remote session yet; the startup notice card is
    // pushed before the History bootstrap arrives.
    app.remote_session_id = None;
    app.set_pending_startup_notice("Launch hotkeys", "cmd+; -> home\ncmd+' -> last project");
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.contains("cmd+;")),
        "card should be visible before bootstrap"
    );

    // The bootstrap for a brand-new session clears the transcript.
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

    // The card must still be present on the idle screen after the bootstrap.
    let card_count = app
        .display_messages()
        .iter()
        .filter(|m| m.content.contains("cmd+;"))
        .count();
    assert_eq!(
        card_count, 1,
        "startup notice should be re-applied exactly once after bootstrap"
    );
}

#[test]
fn test_reload_recovery_turn_runs_before_user_queued_followups() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    // A user follow-up was queued before a mid-turn reload, and History
    // reports the turn was interrupted, so a recovery continuation is queued.
    app.queued_messages.push("queued before reload".to_string());
    let directive = crate::tool::selfdev::ReloadRecoveryDirective {
        reconnect_notice: None,
        continuation_message: "continue interrupted turn".to_string(),
        ..Default::default()
    };
    assert!(remote::queue_reload_continuation_once(
        &mut app,
        "session_reload_queue_order",
        directive,
        "Reload complete - continuing."
    ));

    rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
    assert!(
        app.is_processing,
        "recovery continuation should start a turn"
    );
    assert!(app.hidden_queued_system_messages.is_empty());
    assert_eq!(
        app.queued_messages(),
        &["queued before reload"],
        "user follow-up must wait for the recovery turn to finish"
    );
    assert!(!app.reload_recovery_blocks_queue());
}
