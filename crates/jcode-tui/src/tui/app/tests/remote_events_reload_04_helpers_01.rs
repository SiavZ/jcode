// Purpose: Check model acknowledgements, network waits, resumed drafts and repeated turn notices.
// Invariants: A resumed turn withdraws only an unedited restored draft and same-model updates stay quiet.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_changed_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: std [test]
// └── external: tokio [test]


/// An OAuth -> API-key route switch must update the auth badge immediately,
/// instead of keeping the previous route's server-resolved credential.
#[test]
fn test_remote_model_changed_updates_resolved_credential() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    app.is_remote = true;
    app.remote_provider_name = Some("Claude".to_string());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);

    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
            route_selection: None,
            context_window: None,
            id: 0,
            model: "claude-opus-5-5".to_string(),
            provider_name: Some("Claude".to_string()),
            error: None,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            resolved_credential: Some(jcode_provider_core::ResolvedCredential::ApiKey),
            reasoning_effort: None,
        },
        &mut remote,
    );

    assert_eq!(
        app.remote_resolved_credential,
        Some(jcode_provider_core::ResolvedCredential::ApiKey)
    );
    let data = crate::tui::TuiState::info_widget_data(&app);
    assert_eq!(
        data.auth_method,
        crate::tui::info_widget::AuthMethod::AnthropicApiKey
    );
}

/// The panel's window and the compaction budget must not disagree. Every site that
/// assigns `context_limit` directly used to update the panel while skipping the
/// budget sync, so a correct panel could sit on a stale compaction trigger — about
/// five times too early on a 1M route.
#[test]
fn test_setting_context_limit_also_syncs_the_compaction_budget() {
    let mut app = create_test_app();

    app.set_context_limit_and_sync_budget(1_000_000);

    assert_eq!(
        app.context_limit, 1_000_000,
        "panel must show the new window"
    );
    let budget = app
        .registry
        .compaction()
        .try_read()
        .expect("compaction lock")
        .token_budget();
    assert_eq!(
        budget, 1_000_000,
        "compaction budget must follow the panel limit, or the session compacts early"
    );
}


/// The server re-sends ModelChanged on resume so the client learns the resolved
/// context window. Re-reporting the model the client already runs must adopt the
/// window without announcing a phantom "Switched to model" line.
#[test]
fn test_remote_model_changed_for_same_model_adopts_window_silently() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.is_remote = true;
    app.remote_provider_model = Some("gpt-5.6-terra".to_string());
    let before = app.display_messages().len();

    let crate::protocol::ServerEvent::ModelChanged {
        id,
        model,
        provider_name,
        error,
        resolved_credential,
        reasoning_effort,
        ..
    } = model_changed_event(None, None)
    else {
        unreachable!()
    };
    app.handle_server_event(
        crate::protocol::ServerEvent::ModelChanged {
            route_selection: None,
            id,
            model,
            provider_name,
            context_window: Some(1_000_000),
            error,
            resolved_credential,
            provider_oauth_email: None,
            provider_oauth_account_label: None,
            reasoning_effort,
        },
        &mut remote,
    );

    assert_eq!(app.context_limit, 1_000_000);
    assert!(
        !app.display_messages()[before..]
            .iter()
            .any(|msg| msg.content.contains("Switched to model")),
        "a resume re-report of the same model must not announce a switch"
    );

    app.remote_provider_model = Some("other-model".to_string());
    app.handle_server_event(model_changed_event(None, None), &mut remote);
    assert!(
        app.display_messages()[before..]
            .iter()
            .any(|msg| msg.content.contains("Switched to model: gpt-5.6-terra")),
        "a real switch is still announced"
    );
}


/// Issue #1504: the effort chip must follow the effort the server reports for
/// the switched-to model: adopt a new level, clear on `None`, and leave the
/// running model's effort untouched when the switch fails.
#[test]
fn test_remote_model_changed_updates_reasoning_effort() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.is_remote = true;

    app.remote_reasoning_effort = Some("medium".to_string());
    app.handle_server_event(model_changed_event(None, Some("high")), &mut remote);
    assert_eq!(app.remote_reasoning_effort.as_deref(), Some("high"));

    app.handle_server_event(model_changed_event(None, None), &mut remote);
    assert!(
        app.remote_reasoning_effort.is_none(),
        "a switch to a model without effort must clear the chip"
    );

    app.remote_reasoning_effort = Some("low".to_string());
    app.handle_server_event(
        model_changed_event(Some("switch failed"), None),
        &mut remote,
    );
    assert_eq!(
        app.remote_reasoning_effort.as_deref(),
        Some("low"),
        "a failed switch keeps the running model's effort"
    );
}


#[test]
fn test_server_waiting_for_network_connection_phase_sets_status_and_exempts_stall_guard() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();

    let waiting_phase =
        crate::network_retry::waiting_for_network_connection_phase("listening via ip monitor");
    app.handle_server_event(
        crate::protocol::ServerEvent::ConnectionPhase {
            phase: waiting_phase,
        },
        &mut remote,
    );

    assert!(
        app.is_processing,
        "ConnectionPhase from a server-initiated turn should adopt processing state"
    );
    assert!(
        matches!(
            &app.status,
            ProcessingStatus::WaitingForNetwork { listener } if listener == "listening via ip monitor"
        ),
        "expected ProcessingStatus::WaitingForNetwork, got {:?}",
        app.status
    );

    // Simulate a long offline period exceeding the stream stall timeout.
    app.last_stream_activity = Some(
        Instant::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap_or_else(Instant::now),
    );
    rt.block_on(crate::tui::app::remote::detect_and_cancel_stall(
        &mut app,
        &mut remote,
    ));

    assert!(
        app.is_processing,
        "stall guard must NOT cancel a turn while WaitingForNetwork"
    );
    assert!(
        matches!(app.status, ProcessingStatus::WaitingForNetwork { .. }),
        "status must remain WaitingForNetwork after stall guard tick, got {:?}",
        app.status
    );
}

#[test]
fn restored_failed_prompt_is_withdrawn_when_server_resumes_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    app.last_submitted_input = Some("fix the donut".to_string());
    app.restore_failed_input_to_box();
    assert_eq!(app.input, "fix the donut");

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "t1".to_string(),
            name: "bash".to_string(),
        },
        &mut remote,
    );
    assert!(
        app.input.is_empty(),
        "resumed turn should withdraw restored prompt"
    );
    assert_eq!(app.last_submitted_input.as_deref(), Some("fix the donut"));
}


#[test]
fn edited_restored_prompt_is_kept_when_server_resumes_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.is_remote = true;
    app.last_submitted_input = Some("fix the donut".to_string());
    app.restore_failed_input_to_box();
    app.input.push_str(" please");

    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "t1".to_string(),
            name: "bash".to_string(),
        },
        &mut remote,
    );
    assert_eq!(app.input, "fix the donut please");
}


#[test]
fn reload_notices_collapse_to_single_line() {
    let mut app = create_test_app();
    let before = app.display_messages().len();
    app.push_display_message(DisplayMessage::system(
        "✓ Reconnected successfully.".to_string(),
    ));
    app.push_display_message(DisplayMessage::system(
        "Reload complete - continuing. (3 turns, ~5k tokens)".to_string(),
    ));
    app.push_display_message(DisplayMessage::system(
        "[auto] Your session was interrupted by a server reload. Continue.".to_string(),
    ));
    let msgs = &app.display_messages()[before..];
    assert_eq!(msgs.len(), 1);
    assert!(
        msgs[0]
            .content
            .starts_with("[auto] Your session was interrupted")
    );
}

#[test]
fn account_router_turn_notice_marks_only_the_first_account_failure_per_prompt() {
    let mut app = create_test_app();
    for (cause, expected) in [
        (
            "turn failed (409 Conflict): session already has an active turn",
            false,
        ),
        (
            "turn failed (409 Conflict): selected serverless account is not in the uploaded vault",
            true,
        ),
        (
            "The selected account is missing from the cloud vault.",
            false,
        ),
    ] {
        app.push_turn_notice(DisplayMessage::error(cause), cause);
        assert_eq!(
            app.display_messages().last().unwrap().title.is_some(),
            expected
        );
    }
    app.push_display_message(DisplayMessage::user("Try again"));
    let cause = "The selected account is missing from the cloud vault.";
    app.push_turn_notice(DisplayMessage::error(cause), cause);
    assert_eq!(
        app.display_messages().last().unwrap().title.as_deref(),
        Some("Account router")
    );
}
