// Purpose: Exercise quota deadlines, DNS failures and retry limits. Supply delta history events.
// Invariants: Bound retries and reset hints and exclude offline probes from provider budgets.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/compacted_windows.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/history_panel_authority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/invalid_tool_resumes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_classification.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/tier_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/recent_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/compacted_windows.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/history_panel_authority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/invalid_tool_resumes.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
#[path = "compacted_windows.rs"]
mod compacted_windows;

#[test]
fn test_remote_error_with_retry_after_keeps_pending_for_auto_retry() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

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
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(9);

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 9,
            message: "rate limited".to_string(),
            retry_after_secs: Some(3),
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(!app.is_processing);
    assert!(matches!(app.status, ProcessingStatus::Idle));
    assert!(app.current_message_id.is_none());
    assert!(app.rate_limit_reset.is_some());
    assert!(app.rate_limit_pending_message.is_some());

    let last = app
        .display_messages()
        .last()
        .expect("missing rate-limit status message");
    assert_eq!(last.role, "system");
    assert!(last.content.contains("Will auto-retry in 3 seconds"));
}

#[test]
fn test_remote_openference_window_quota_holds_turn_until_resets_at() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "keep going".to_string(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(11);

    let resets_at = (chrono::Utc::now() + chrono::Duration::hours(2))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let message = format!(
        "OpenAI-compatible chat request failed\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: GLM-5.3\n  status: 402 Payment Required\n  response: {{\"error\":\"Request limit exceeded (1500 per 5 hours). Top up your balance to continue.\",\"type\":\"insufficient_quota\",\"code\":\"window_quota_exceeded\",\"resets_at\":\"{resets_at}\"}}"
    );

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 11,
            message,
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(!app.is_processing);
    assert!(matches!(app.status, ProcessingStatus::Idle));
    let reset = app
        .rate_limit_reset
        .expect("turn should be held for resume");
    let wait = reset.saturating_duration_since(std::time::Instant::now());
    assert!(wait > std::time::Duration::from_secs(2 * 3600 - 60));
    assert!(wait <= std::time::Duration::from_secs(2 * 3600 + 60));
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .map(|p| p.content.as_str()),
        Some("keep going")
    );
    let last = app.display_messages().last().expect("missing hold notice");
    assert!(
        last.content.contains("auto-resuming in 2h"),
        "{}",
        last.content
    );
}

#[test]
fn test_rate_limit_notice_survives_out_of_range_reset_secs() {
    let mut app = create_test_app();
    for secs in [u64::MAX, i64::MAX as u64 + 1, i64::MAX as u64] {
        let (line, _) = app.rate_limit_notice_with_nudge(secs);
        assert!(line.contains("auto-resuming in"), "{line}");
        assert!(!line.contains("(at "), "{line}");
    }
    let (line, _) = app.rate_limit_notice_with_nudge(2 * 3600);
    assert!(line.contains("auto-resuming in 2h 00m (at "), "{line}");
}

#[path = "overload_replay.rs"]
mod overload_replay;

#[path = "overload_classification.rs"]
mod overload_classification;

const OPENFERENCE_529: &str = "OpenAI-compatible chat request failed\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: GLM-5.3\n  status: 529 <unknown status code>\n  response: data: {\"error\":{\"message\":\"We're experiencing heavy usage right now, please try again in a moment.\",\"type\":\"server_error\"}}";

fn held_user_turn(content: &str, auto_retry: bool, retry_attempts: u8) -> PendingRemoteMessage {
    PendingRemoteMessage {
        jarvis_voice: false,
        content: content.to_string(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry,
        retry_attempts,
        retry_at: None,
        overload_attempts: 0,
    }
}

#[test]
fn test_remote_openference_json_rate_limit_holds_user_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut pending = held_user_turn("continue the adapter", false, 0);
    pending.images = vec![("image/png".to_string(), "saved-image".to_string())];
    pending.system_reminder = Some("preserve the existing files".to_string());
    app.rate_limit_pending_message = Some(pending.clone());
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(41);

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 41,
            message: "OpenAI-compatible chat request failed\n  status: 429 Too Many Requests\n  response: {\"error\":\"Rate limit exceeded. Too many requests per minute.\",\"type\":\"rate_limit_error\",\"code\":\"rate_limit_exceeded\",\"retry_after_seconds\":2,\"max_rpm\":25}".to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(!app.is_processing);
    let held = app
        .rate_limit_pending_message
        .as_ref()
        .expect("rate-limited turn held");
    assert_eq!(held.content, pending.content);
    assert_eq!(held.images, pending.images);
    assert_eq!(held.system_reminder, pending.system_reminder);
    assert_eq!(held.retry_attempts, 1);
    let wait = app
        .rate_limit_reset
        .expect("retry scheduled")
        .saturating_duration_since(std::time::Instant::now());
    assert!(wait <= std::time::Duration::from_secs(2));
    assert!(wait > std::time::Duration::from_secs(1));
}

#[test]
fn test_remote_stale_quota_reset_stops_after_bounded_resumes() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.auto_poke_incomplete_todos = true;
    app.last_submitted_input = Some("continue the adapter".to_string());
    app.rate_limit_pending_message = Some(held_user_turn("continue the adapter", false, 0));
    let error = "OpenAI-compatible chat request failed\n  status: 402 Payment Required\n  response: {\"error\":\"Request limit exceeded (1500 per 5 hours). Top up your balance to continue.\",\"type\":\"insufficient_quota\",\"code\":\"window_quota_exceeded\",\"resets_at\":\"2026-10-03T04:00:00.000Z\"}";

    for attempt in 1..=App::AUTO_RETRY_MAX_ATTEMPTS {
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: u64::from(attempt),
                message: error.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .expect("hold within budget");
        assert_eq!(pending.retry_attempts, attempt);
        assert!(app.rate_limit_reset.is_some());
    }

    app.is_processing = true;
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 99,
            message: error.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(
        app.rate_limit_pending_message.is_none(),
        "no fourth automatic resend"
    );
    assert!(app.rate_limit_reset.is_none());
    assert!(
        !app.auto_poke_incomplete_todos,
        "auto-poke must not restart the loop"
    );
    assert_eq!(app.input, "continue the adapter");
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.contains("Rate-limit retry limit reached"))
    );
}

#[path = "invalid_tool_resumes.rs"]
mod invalid_tool_resumes;

#[test]
fn test_remote_provider_dns_failure_has_bounded_resumes() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.auto_poke_incomplete_todos = true;
    app.auto_poke_default_on = true;
    app.last_submitted_input = Some("continue the adapter".to_string());
    app.rate_limit_pending_message = Some(held_user_turn("continue the adapter", false, 0));
    let error = "Failed to send OpenAI-compatible chat request: client error (Connect): dns error: failed to lookup address information: nodename nor servname provided, or not known";

    for attempt in 1..=App::AUTO_RETRY_MAX_ATTEMPTS {
        app.is_processing = true;
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: u64::from(attempt),
                message: error.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .expect("held within budget");
        assert_eq!(pending.retry_attempts, attempt);
        assert!(matches!(
            app.status,
            ProcessingStatus::WaitingForNetwork { .. }
        ));
        let wait = app
            .rate_limit_reset
            .unwrap()
            .saturating_duration_since(std::time::Instant::now());
        assert!(wait <= std::time::Duration::from_secs(5 * u64::from(attempt)));
    }
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 99,
            message: error.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    assert!(!app.auto_poke_incomplete_todos);
    assert!(!app.auto_poke_default_on);
    assert_eq!(app.input, "continue the adapter");
}

#[test]
fn test_offline_probes_do_not_consume_provider_retry_budget() {
    let mut app = create_test_app();
    app.rate_limit_pending_message = Some(held_user_turn("continue", true, 2));
    for _ in 0..10 {
        assert!(app.schedule_pending_remote_network_wait("network probe still failing"));
    }
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .unwrap()
            .retry_attempts,
        2
    );
}

#[test]
fn test_remote_retry_hint_is_clamped_before_scheduling() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.rate_limit_pending_message = Some(held_user_turn("continue", false, 0));
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 99,
            message: "rate limited".to_string(),
            retry_after_secs: Some(u64::MAX),
            server_resumes: false,
        },
        &mut remote,
    );
    let wait = app
        .rate_limit_reset
        .unwrap()
        .saturating_duration_since(std::time::Instant::now());
    assert!(wait <= std::time::Duration::from_secs(24 * 60 * 60));
    assert_eq!(
        app.rate_limit_pending_message
            .as_ref()
            .unwrap()
            .retry_attempts,
        1
    );
}

#[path = "tier_reports.rs"]
mod tier_reports;

#[path = "history_panel_authority.rs"]
mod history_panel_authority;

fn delta_history_event(
    session_id: &str,
    messages: Vec<crate::protocol::HistoryMessage>,
    messages_base_count: Option<usize>,
) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::History {
        account_labels: Vec::new(),
        messages_base_count,
        images_unchanged: false,
        id: 1,
        session_id: session_id.to_string(),
        messages,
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
        available_service_tiers: None,
        compaction_mode: crate::config::CompactionMode::Reactive,
        activity: None,
        side_panel: crate::side_panel::SidePanelSnapshot::default(),
        applets: Default::default(),
    }
}
