// Purpose: Exercise reconnect markers, background task notices and service tier confirmation.
// Invariants: Scope reconnect effects to the session and keep the configured tier until acknowledgement.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_01.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/recovery_directives.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/restored_session_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
#[test]
fn test_handle_server_event_service_tier_changed_mentions_next_request_when_streaming() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.is_processing = true;

    let redraw = app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierChanged {
            id: 7,
            pending: false,
            service_tier: Some("priority".to_string()),
            error: None,
        },
        &mut remote,
    );

    assert!(
        redraw,
        "tier configuration acknowledgement must redraw immediately"
    );
    assert_eq!(app.remote_service_tier, Some("priority".to_string()));
    assert_eq!(
        app.status_notice(),
        Some("Fast: on (next request)".to_string())
    );

    let last = app.display_messages().last().expect("missing response");
    assert_eq!(
        last.content,
        "✓ Fast mode configured on (Fast)\nRequested for the next provider request, including later in this turn. The current in-flight request is unchanged. Provider acceptance is not yet confirmed."
    );
}

#[test]
fn test_service_tier_pending_keeps_configured_tier_until_confirmation() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.remote_service_tier = Some("priority".to_string());
    let before = app.display_messages().len();
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierChanged {
            id: 8,
            pending: true,
            service_tier: None,
            error: None,
        },
        &mut remote,
    );
    assert_eq!(app.remote_service_tier.as_deref(), Some("priority"));
    assert_eq!(app.display_messages().len(), before + 1);
    assert_eq!(
        app.status_notice().as_deref(),
        Some("Speed: change requested (waiting)")
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::ServiceTierChanged {
            id: 8,
            pending: false,
            service_tier: Some("ultrafast".to_string()),
            error: None,
        },
        &mut remote,
    );
    assert_eq!(app.remote_service_tier.as_deref(), Some("ultrafast"));
    assert_eq!(app.display_messages().len(), before + 2);
    assert!(
        app.display_messages()
            .last()
            .unwrap()
            .content
            .contains("configured on (Ultrafast)")
    );
}

#[test]
fn test_service_tier_old_protocol_response_is_single_configuration_confirmation() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let event = serde_json::from_value(serde_json::json!({
        "type": "service_tier_changed", "id": 9, "service_tier": "ultrafast"
    }))
    .expect("old server tier event must deserialize");
    let before = app.display_messages().len();
    app.handle_server_event(event, &mut remote);
    assert_eq!(app.display_messages().len(), before + 1);
    assert_eq!(app.remote_service_tier.as_deref(), Some("ultrafast"));
    assert!(
        app.display_messages()
            .last()
            .unwrap()
            .content
            .contains("Provider acceptance is not yet confirmed")
    );
}

#[test]
fn test_reload_handoff_active_when_server_reload_flag_set() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let state = remote::RemoteRunState {
        server_reload_in_progress: true,
        ..Default::default()
    };

    assert!(remote::reload_handoff_active(&state));

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn test_reload_handoff_inactive_without_flag_or_marker() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let state = remote::RemoteRunState::default();

    assert!(!remote::reload_handoff_active(&state));

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn test_reload_handoff_active_when_reload_marker_present() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    crate::server::write_reload_state(
        "reload-marker-test",
        "test-hash",
        crate::server::ReloadPhase::Starting,
        None,
    );

    let state = remote::RemoteRunState {
        ..Default::default()
    };

    assert!(remote::reload_handoff_active(&state));

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn test_reload_handoff_active_when_socket_ready_marker_present() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    crate::server::write_reload_state(
        "reload-marker-test",
        "test-hash",
        crate::server::ReloadPhase::SocketReady,
        None,
    );

    let state = remote::RemoteRunState::default();

    assert!(remote::reload_handoff_active(&state));

    crate::server::clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[path = "recovery_directives.rs"]
mod recovery_directives;

#[test]
fn test_finalize_reload_reconnect_marker_only_does_not_queue_selfdev_continuation() {
    let mut app = create_test_app();
    app.reload_info
        .push("Reloaded with build abc1234".to_string());

    remote::finalize_reload_reconnect(
        &mut app,
        Some("ses_test_marker_only"),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: None,
            has_client_reload_marker: true,
        },
        false,
    );

    assert!(app.hidden_queued_system_messages.is_empty());
    assert!(app.reload_info.is_empty());
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.role == "system" && m.content.starts_with("Reload complete - continuing"))
    );
}

#[test]
fn test_same_session_fast_path_allowed_for_non_reload_reconnect() {
    assert!(remote::should_use_same_session_fast_path(
        true,
        Some("ses_same"),
        Some("ses_same"),
        true,
        false,
    ));
}

#[test]
fn test_same_session_fast_path_disabled_when_reload_needs_server_history() {
    assert!(!remote::should_use_same_session_fast_path(
        true,
        Some("ses_same"),
        Some("ses_same"),
        true,
        true,
    ));
}

#[test]
fn test_reload_persisted_background_tasks_note_mentions_running_task() {
    let session_id = crate::id::new_id("ses_bg_note");
    let manager = crate::background::global();
    let info = manager.reserve_task_info();
    let started_at = chrono::Utc::now().to_rfc3339();
    let rt = tokio::runtime::Runtime::new().unwrap();

    rt.block_on(manager.register_detached_task(
        &info,
        "bash",
        None,
        &session_id,
        std::process::id(),
        &started_at,
        true,
        false,
    ));

    let note = reload_persisted_background_tasks_note(&session_id);

    assert!(note.contains(&info.task_id));
    assert!(note.contains("Do not rerun those commands"));
    assert!(note.contains("Do not start a second copy"));

    cleanup_background_task_files(&info.task_id);
}

#[test]
fn test_finalize_reload_reconnect_mentions_persisted_background_task() {
    let _guard = crate::storage::lock_test_env();
    let mut app = create_test_app();
    let session_id = crate::id::new_id("ses_reload_bg");
    let reload_ctx = crate::tool::selfdev::ReloadContext {
        task_context: Some("Waiting for cargo build --release".to_string()),
        version_before: "v0.1.100".to_string(),
        version_after: "abc1234".to_string(),
        session_id: session_id.clone(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    };
    reload_ctx.save().expect("save reload context");

    let manager = crate::background::global();
    let info = manager.reserve_task_info();
    let started_at = chrono::Utc::now().to_rfc3339();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(manager.register_detached_task(
        &info,
        "bash",
        None,
        &session_id,
        std::process::id(),
        &started_at,
        true,
        false,
    ));

    remote::finalize_reload_reconnect(
        &mut app,
        Some(session_id.as_str()),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: Some(reload_ctx.clone()),
            has_client_reload_marker: false,
        },
        false,
    );

    assert_eq!(app.hidden_queued_system_messages.len(), 1);
    let continuation = &app.hidden_queued_system_messages[0];
    assert!(continuation.contains("Persisted background task(s)"));
    assert!(continuation.contains(&info.task_id));
    assert!(continuation.contains("Do not rerun those commands"));
    assert!(continuation.contains("Do not start a second copy"));

    cleanup_background_task_files(&info.task_id);
    cleanup_reload_context_file(&session_id);
}

#[test]
fn test_finalize_reload_reconnect_is_session_scoped_across_reconnect_order() {
    let _guard = crate::storage::lock_test_env();
    let mut app_a = create_test_app();
    let mut app_b = create_test_app();
    let session_a = crate::id::new_id("ses_reload_a");
    let session_b = crate::id::new_id("ses_reload_b");

    let ctx_a = crate::tool::selfdev::ReloadContext {
        task_context: Some("resume session A".to_string()),
        version_before: "old-a".to_string(),
        version_after: "new-a".to_string(),
        session_id: session_a.clone(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    };
    let ctx_b = crate::tool::selfdev::ReloadContext {
        task_context: Some("resume session B".to_string()),
        version_before: "old-b".to_string(),
        version_after: "new-b".to_string(),
        session_id: session_b.clone(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    };
    ctx_a.save().expect("save reload context a");
    ctx_b.save().expect("save reload context b");

    remote::finalize_reload_reconnect(
        &mut app_b,
        Some(session_b.as_str()),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: Some(ctx_b.clone()),
            has_client_reload_marker: false,
        },
        false,
    );

    assert_eq!(app_b.hidden_queued_system_messages.len(), 1);
    assert!(app_b.hidden_queued_system_messages[0].contains("new-b"));
    assert!(
        crate::tool::selfdev::ReloadContext::peek_for_session(&session_a)
            .expect("peek session a")
            .is_some(),
        "session A context should remain available after session B reconnects first"
    );
    assert!(
        crate::tool::selfdev::ReloadContext::peek_for_session(&session_b)
            .expect("peek session b")
            .is_none(),
        "session B context should be consumed by its own reconnect"
    );

    remote::finalize_reload_reconnect(
        &mut app_a,
        Some(session_a.as_str()),
        remote::ReloadReconnectHints {
            reload_ctx_for_session: Some(ctx_a.clone()),
            has_client_reload_marker: false,
        },
        false,
    );

    assert_eq!(app_a.hidden_queued_system_messages.len(), 1);
    assert!(app_a.hidden_queued_system_messages[0].contains("new-a"));
    assert!(
        crate::tool::selfdev::ReloadContext::peek_for_session(&session_a)
            .expect("peek session a after consume")
            .is_none(),
        "session A context should be consumed only by session A reconnect"
    );
}

#[test]
fn test_finalize_reload_reconnect_supports_repeated_reload_cycles_for_same_session() {
    let _guard = crate::storage::lock_test_env();
    let session_id = crate::id::new_id("ses_reload_loop");

    for cycle in 0..3 {
        let mut app = create_test_app();
        let version_after = format!("loop-build-{}", cycle);
        let reload_ctx = crate::tool::selfdev::ReloadContext {
            task_context: Some(format!("reload loop cycle {}", cycle)),
            version_before: format!("loop-prev-{}", cycle),
            version_after: version_after.clone(),
            session_id: session_id.clone(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        };
        reload_ctx.save().expect("save loop reload context");

        remote::finalize_reload_reconnect(
            &mut app,
            Some(session_id.as_str()),
            remote::ReloadReconnectHints {
                reload_ctx_for_session: Some(reload_ctx.clone()),
                has_client_reload_marker: false,
            },
            false,
        );

        assert_eq!(app.hidden_queued_system_messages.len(), 1);
        assert!(app.hidden_queued_system_messages[0].contains(&version_after));
        assert!(
            crate::tool::selfdev::ReloadContext::peek_for_session(&session_id)
                .expect("peek loop reload context")
                .is_none(),
            "reload context should be consumed each cycle"
        );
    }
}

#[path = "restored_session_state.rs"]
mod restored_session_state;
