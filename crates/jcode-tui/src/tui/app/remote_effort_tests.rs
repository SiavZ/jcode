// Purpose: Exercise picker and keyboard effort forwarding through a dummy server.
// Invariants: Transport errors and rejected switches must restore the last confirmed effort.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_effort_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
// Purpose: check model-picker reasoning requests against remote acknowledgements.
/// Regression for issue #427: picking a model and a reasoning level (e.g.
/// gpt-5.5 at high) in remote mode must forward the chosen effort to the
/// server after the model-switch request. Previously the effort was applied
/// only to the local stand-in provider, so the server kept its configured
/// default (low by default) and silently ran the new model at low effort.
#[test]
fn forward_pending_reasoning_effort_sends_effort_request_to_server() {
    use tokio::io::AsyncBufReadExt;

    let mut app = create_test_app();
    app.is_remote = true;
    app.pending_reasoning_effort = Some("high".to_string());

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let line = rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let peer = remote
            .take_dummy_peer()
            .expect("dummy remote should retain peer stream");
        let (reader, _writer) = peer.into_split();
        let mut reader = tokio::io::BufReader::new(reader);

        super::forward_pending_reasoning_effort(&mut app, &mut remote).await;

        let mut line = String::new();
        reader
            .read_line(&mut line)
            .await
            .expect("effort request should be readable by peer");
        line
    });

    match serde_json::from_str::<crate::protocol::Request>(&line)
        .expect("effort request should deserialize")
    {
        crate::protocol::Request::SetReasoningEffort { effort, .. } => {
            assert_eq!(effort, "high", "the picker-selected effort must be sent");
        }
        other => panic!("expected SetReasoningEffort request, got {:?}", other),
    }

    assert!(
        app.pending_reasoning_effort.is_none(),
        "staged effort must be consumed after dispatch"
    );
    assert_eq!(
        app.remote_reasoning_effort_hint().as_deref(),
        Some("high"),
        "the pending request should guide subsequent effort changes"
    );
    assert!(
        app.suppress_next_reasoning_effort_message,
        "picker-staged effort should suppress the duplicate Reasoning effort transcript line"
    );

    // The companion ReasoningEffortChanged event should update state without
    // emitting a second transcript message after ModelChanged.
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        super::server_events::handle_server_event(
            &mut app,
            crate::protocol::ServerEvent::ReasoningEffortChanged {
                id: 1,
                effort: Some("high".to_string()),
                model: Some("gpt-5.5".to_string()),
                error: None,
            },
            &mut remote,
        );
        assert!(
            !app.display_messages
                .iter()
                .any(|msg| msg.content.contains("Reasoning effort →")),
            "picker-staged ReasoningEffortChanged should not duplicate the model switch message"
        );

        // A subsequent standalone ReasoningEffortChanged (e.g. from `/effort`)
        // must still announce the change in the transcript.
        super::server_events::handle_server_event(
            &mut app,
            crate::protocol::ServerEvent::ReasoningEffortChanged {
                id: 2,
                effort: Some("medium".to_string()),
                model: None,
                error: None,
            },
            &mut remote,
        );
    });
    assert!(
        app.display_messages
            .iter()
            .any(|msg| msg.content.contains("✓ Reasoning effort → Medium")),
        "standalone ReasoningEffortChanged should still appear in the transcript"
    );
}

#[test]
fn staged_effort_rejection_restores_last_confirmed_including_default() {
    let _env = crate::storage::lock_test_env();
    for confirmed in [None, Some("high")] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-5.5".into());
        app.remote_reasoning_effort = confirmed.map(str::to_string);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        for level in ["xhigh", "max"] {
            app.pending_reasoning_effort = Some(level.into());
            rt.block_on(super::forward_pending_reasoning_effort(
                &mut app,
                &mut remote,
            ));
            assert_eq!(app.remote_reasoning_effort_hint().as_deref(), Some(level));
            assert_eq!(app.remote_reasoning_effort.as_deref(), confirmed);
        }
        app.handle_server_event(
            ServerEvent::ReasoningEffortChanged {
                model: None,
                id: 1,
                effort: None,
                error: Some("unsupported effort".into()),
            },
            &mut remote,
        );
        assert_eq!(
            app.remote_reasoning_effort.as_deref(),
            confirmed,
            "multiple optimistic requests must restore first confirmed state"
        );
        app.pending_reasoning_effort = Some("medium".into());
        rt.block_on(super::forward_pending_reasoning_effort(
            &mut app,
            &mut remote,
        ));
        app.handle_server_event(
            ServerEvent::ReasoningEffortChanged {
                model: None,
                id: 3,
                effort: Some("medium".into()),
                error: None,
            },
            &mut remote,
        );
        app.handle_server_event(
            ServerEvent::ReasoningEffortChanged {
                model: None,
                id: 4,
                effort: None,
                error: Some("late failure".into()),
            },
            &mut remote,
        );
        assert_eq!(app.remote_reasoning_effort.as_deref(), Some("medium"));
    }
}

#[test]
fn remote_effort_hotkey_restores_confirmed_state_on_rejection_and_send_failure() {
    let _env = crate::storage::lock_test_env();
    for send_failure in [false, true] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-5.5".into());
        app.remote_reasoning_effort = Some("high".into());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        if send_failure {
            remote.close_dummy_peer();
            assert!(
                rt.block_on(super::key_handling::apply_remote_effort_direction(
                    &mut app,
                    &mut remote,
                    1
                ))
                .is_err()
            );
        } else {
            for _ in 0..2 {
                rt.block_on(super::key_handling::apply_remote_effort_direction(
                    &mut app,
                    &mut remote,
                    1,
                ))
                .unwrap();
            }
            assert_eq!(app.remote_reasoning_effort_hint().as_deref(), Some("max"));
            assert_eq!(app.remote_reasoning_effort.as_deref(), Some("high"));
            app.handle_server_event(
                ServerEvent::ReasoningEffortChanged {
                    model: None,
                    id: 1,
                    effort: None,
                    error: Some("unsupported effort".into()),
                },
                &mut remote,
            );
        }
        assert_eq!(app.remote_reasoning_effort.as_deref(), Some("high"));
    }
}

#[test]
fn authoritative_effort_reports_clear_stale_picker_rollback() {
    let _env = crate::storage::lock_test_env();
    for (kind, authoritative) in [
        ("model_changed", Some("high")),
        ("model_changed", None),
        ("history", Some("high")),
    ] {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-5.5".into());
        app.remote_session_id = Some("effort-authority".into());
        app.remote_reasoning_effort = Some("low".into());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        app.pending_reasoning_effort = Some("max".into());
        rt.block_on(super::forward_pending_reasoning_effort(
            &mut app,
            &mut remote,
        ));
        let event: ServerEvent = serde_json::from_value(serde_json::json!({
            "type": kind, "id": 2, "model": "gpt-5.5",
            "provider_name": "openai", "provider_model": "gpt-5.5",
            "session_id": "effort-authority", "messages": [],
            "reasoning_effort": authoritative, "context_window": 200000
        }))
        .unwrap();
        app.handle_server_event(event, &mut remote);
        assert_eq!(app.remote_reasoning_effort.as_deref(), authoritative);
        app.handle_server_event(
            ServerEvent::ReasoningEffortChanged {
                model: None,
                id: 1,
                effort: None,
                error: Some("stale rejection".into()),
            },
            &mut remote,
        );
        assert_eq!(app.remote_reasoning_effort.as_deref(), authoritative);
    }
}

#[test]
fn staged_effort_send_failure_preserves_confirmed_chip() {
    let _env = crate::storage::lock_test_env();
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_reasoning_effort = Some("high".into());
    app.pending_reasoning_effort = Some("max".into());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.close_dummy_peer();
    rt.block_on(super::forward_pending_reasoning_effort(
        &mut app,
        &mut remote,
    ));
    assert_eq!(app.remote_reasoning_effort.as_deref(), Some("high"));
    assert!(app.pending_reasoning_effort.is_none());
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.contains("Failed to request reasoning effort"))
    );
}
