// Purpose: Distinguish retrying execution from delivering a recovery directive again.
// Invariants: Keep the retry marker on the final wire reminder and avoid repeating it on cloud retries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// └── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
fn reload_replay_history(
    session_id: &str,
    directive: crate::protocol::ReloadRecoverySnapshot,
) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::History {
        account_labels: Vec::new(),
        id: 1,
        session_id: session_id.to_string(),
        messages: vec![crate::protocol::HistoryMessage {
            response_stats: None,
            role: "assistant".to_string(),
            content: "Work interrupted by reload".to_string(),
            tool_calls: None,
            tool_data: None,
        }],
        messages_base_count: None,
        images_unchanged: false,
        images: vec![],
        provider_name: None,
        provider_model: None,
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
        reload_recovery: Some(directive),
        connection_type: None,
        status_detail: None,
        upstream_provider: None,
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        resolved_credential: None,
        reasoning_effort: None,
        service_tier: None,
        available_service_tiers: None,
        compaction_mode: crate::config::CompactionMode::Reactive,
        activity: None,
        side_panel: Default::default(),
        applets: Default::default(),
    }
}

fn reload_replay_context(session_id: &str) -> ReloadContext {
    ReloadContext {
        task_context: None,
        version_before: "old-build".to_string(),
        version_after: "new-build".to_string(),
        session_id: session_id.to_string(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    }
}

#[test]
fn reload_recovery_execution_retries_are_not_delivery_replays() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    connection.mark_history_loaded();
    let directive = ReloadContext::recovery_directive(
        Some(&reload_replay_context("reload_retry")),
        true,
        "",
        None,
    )
    .unwrap();
    let original = directive.continuation_message;

    // Initial delivery must still exactly match the durable recovery record.
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut connection,
        String::new(),
        vec![],
        true,
        Some(original.clone()),
        true,
        0,
    ))
    .unwrap();
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .unwrap()
            .system_reminder
            .as_deref(),
        Some(original.as_str())
    );

    // Model a provider failure after acceptance and a confirmed fallback switch.
    // The server has already marked the original reload intent delivered.
    app.is_processing = false;
    app.pending_fallback_resend = Some(FallbackResendPayload {
        retry_attempts: 0,
        content: String::new(),
        images: vec![],
        is_system: true,
        auto_retry: true,
        system_reminder: Some(original.clone()),
        raw_input: None,
    });
    rt.block_on(remote::process_remote_followups(&mut app, &mut connection));
    assert!(app.is_processing);
    assert!(app.pending_fallback_resend.is_none());
    let pending = app.rate_limit_pending_message.as_ref().unwrap();
    assert!(
        pending.content.is_empty(),
        "do not echo another user prompt"
    );
    assert_eq!(pending.retry_attempts, 1);
    let retry = pending.system_reminder.clone().unwrap();
    assert_ne!(
        retry, original,
        "an exact replay is suppressed by the server"
    );
    assert!(retry.contains("Retry the interrupted execution"));
    assert!(
        retry.ends_with(&original),
        "preserve the recovery instructions"
    );

    // Same-route retries share the fix and must not grow the reminder each time.
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut connection,
        String::new(),
        vec![],
        true,
        Some(retry.clone()),
        true,
        2,
    ))
    .unwrap();
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .unwrap()
            .system_reminder
            .as_deref(),
        Some(retry.as_str())
    );
}

#[test]
fn reload_recovery_cloud_retry_marks_final_wire_reminder() {
    use tokio::io::AsyncBufReadExt;

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for existing in [None, Some("Additional recovery instructions".to_string())] {
        let mut app = create_test_app();
        app.is_remote = true;
        let session = super::commands::active_session_id(&app);
        let original = ReloadContext::recovery_directive(
            Some(&reload_replay_context(&session)),
            true,
            "",
            None,
        )
        .unwrap()
        .continuation_message;
        app.cloud_recovery_context = Some((session, original.clone()));
        app.cloud_recovery_auto_pending = true;
        let mut connection = crate::tui::backend::RemoteConnection::dummy();
        let mut peer = tokio::io::BufReader::new(connection.take_dummy_peer().unwrap());
        rt.block_on(async {
            remote::begin_remote_send(
                &mut app,
                &mut connection,
                String::new(),
                vec![],
                true,
                existing.clone(),
                true,
                1,
            )
            .await
            .unwrap();
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(1), peer.read_line(&mut line))
                .await
                .unwrap()
                .unwrap();
            let wire: serde_json::Value = serde_json::from_str(&line).unwrap();
            let reminder = wire["system_reminder"].as_str().unwrap();
            assert!(reminder.starts_with("<system-reminder>Retry the interrupted execution"));
            assert!(reminder.ends_with(&original));
            if let Some(existing) = existing.as_ref() {
                assert!(reminder.contains(existing));
            }
            assert!(app.cloud_recovery_context.is_none());
            assert!(!app.cloud_recovery_auto_pending);
            let pending = app.rate_limit_pending_message.clone().unwrap();
            assert_eq!(pending.system_reminder.as_deref(), Some(reminder));

            // A manual fallback can reset the retry budget. That must not
            // strip execution identity or add another wrapper on the wire.
            remote::begin_remote_send(
                &mut app,
                &mut connection,
                pending.content,
                pending.images,
                pending.is_system,
                pending.system_reminder,
                pending.auto_retry,
                0,
            )
            .await
            .unwrap();
            let mut retry_line = String::new();
            tokio::time::timeout(Duration::from_secs(1), peer.read_line(&mut retry_line))
                .await
                .unwrap()
                .unwrap();
            let retry_wire: serde_json::Value = serde_json::from_str(&retry_line).unwrap();
            assert_eq!(retry_wire["system_reminder"], wire["system_reminder"]);
        });
    }
}

#[test]
fn reload_recovery_same_route_tick_marks_execution_retry() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.auto_poke_incomplete_todos = false;
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    connection.mark_history_loaded();
    let original = ReloadContext::recovery_directive(
        Some(&reload_replay_context("reload_same_route_retry")),
        true,
        "",
        None,
    )
    .unwrap()
    .continuation_message;
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut connection,
        String::new(),
        vec![],
        true,
        Some(original.clone()),
        true,
        0,
    ))
    .unwrap();
    app.is_processing = false;
    assert!(app.schedule_pending_remote_retry("provider interrupted"));
    app.rate_limit_reset = Some(Instant::now() - Duration::from_secs(1));
    rt.block_on(remote::handle_tick(&mut app, &mut connection));
    let pending = app.rate_limit_pending_message.as_ref().unwrap();
    assert!(app.is_processing);
    assert_eq!(pending.retry_attempts, 1);
    let reminder = pending.system_reminder.as_deref().unwrap();
    assert!(reminder.starts_with("<system-reminder>Retry the interrupted execution"));
    assert!(reminder.ends_with(&original));
}

#[test]
fn reload_recovery_cloud_only_retry_marks_final_reminder_once() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    let session = super::commands::active_session_id(&app);
    app.cloud_recovery_context = Some((session, "Recover the cloud environment".to_string()));
    let mut connection = crate::tui::backend::RemoteConnection::dummy();
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut connection,
        String::new(),
        vec![],
        true,
        None,
        true,
        1,
    ))
    .unwrap();
    let reminder = app
        .rate_limit_pending_message
        .as_ref()
        .unwrap()
        .system_reminder
        .clone()
        .unwrap();
    assert!(reminder.starts_with("<system-reminder>Retry the interrupted execution"));
    assert!(reminder.ends_with("Recover the cloud environment"));
    assert!(app.cloud_recovery_context.is_none());
    rt.block_on(remote::begin_remote_send(
        &mut app,
        &mut connection,
        String::new(),
        vec![],
        true,
        Some(reminder.clone()),
        true,
        2,
    ))
    .unwrap();
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .unwrap()
            .system_reminder
            .as_deref(),
        Some(reminder.as_str())
    );
}

#[path = "reload_recovery_replay/reload_delivery.rs"]
mod reload_delivery;
