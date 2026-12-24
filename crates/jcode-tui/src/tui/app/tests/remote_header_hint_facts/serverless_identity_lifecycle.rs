// Purpose: Check how long a hosted identity stays after control replies, catalog updates and new requests.
// Invariants: Catalog and control replies keep the identity. A new inference clears it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/serverless_identity_lifecycle.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
#[test]
fn serverless_live_identity_preserves_control_acks() {
    with_temp_jcode_home(|| {
        let mut app = provisional_facts_app(HOSTED_IDENTITY_MODEL);
        app.remote_provider_name = Some("serverless".into());
        app.remote_session_facts_provisional = false;
        app.remote_model_switch_in_flight = true;
        app.pending_automatic_failover_request_id = Some(91);
        app.model_catalog_after_history = false;
        app.is_processing = true;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        assert!(app.handle_server_event(serverless_identity_event(0, None), &mut remote));
        assert_eq!(
            app.info_widget_data().auth_method,
            crate::tui::info_widget::AuthMethod::OpenAIApiKey
        );
        assert!(app.remote_model_switch_in_flight);
        assert_eq!(app.pending_automatic_failover_request_id, Some(91));
        assert!(!app.model_catalog_after_history);
        assert_eq!(app.remote_reasoning_effort.as_deref(), Some("medium"));
        assert!(
            app.handle_server_event(serverless_identity_event(91, Some("chosen")), &mut remote)
        );
        assert!(!app.remote_model_switch_in_flight);
        assert!(app.pending_automatic_failover_request_id.is_none());
        assert!(app.model_catalog_after_history);
        assert_eq!(app.startup_oauth_account_label().as_deref(), Some("chosen"));
        assert!(app.confirmed_serverless_account_key().is_none());
        assert!(app.session.route_api_method.is_none());
    });
}

#[test]
fn serverless_live_identity_survives_catalog_but_not_new_inference() {
    use crate::protocol::{ServerEvent, TurnIdentity};
    use jcode_provider_core::ResolvedCredential;
    with_temp_jcode_home(|| {
        let mut app = provisional_facts_app(HOSTED_IDENTITY_MODEL);
        app.remote_provider_name = Some("serverless".into());
        app.remote_session_id = Some("hosted-test".into());
        app.remote_session_facts_provisional = false;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let identity = |turn_id| TurnIdentity {
            runtime_generation: "runtime".into(),
            turn_id,
        };
        let update = |turn_id, label| ServerEvent::TurnEvent {
            identity: identity(turn_id),
            event: Box::new(serverless_identity_event(0, label)),
            usage_recovery: None,
        };
        let history =
            |credential: Option<ResolvedCredential>, label: Option<&str>, server: Option<&str>| {
                serde_json::from_value(serde_json::json!({
                    "type": "history",
                    "id": 1,
                    "session_id": "hosted-test",
                    "server_name": server,
                    "messages": [],
                    "provider_model": HOSTED_IDENTITY_MODEL,
                    "provider_name": "serverless",
                    "resolved_credential": credential,
                    "provider_oauth_account_label": label
                }))
                .unwrap()
            };
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity(1),
            },
            &mut remote,
        );
        assert!(app.handle_server_event(update(1, None), &mut remote));
        for event in [
            history(Some(ResolvedCredential::Oauth), Some("stale"), None),
            history(Some(ResolvedCredential::ApiKey), None, Some("daemon")),
        ] {
            app.handle_server_event(event, &mut remote);
            assert_eq!(
                app.confirmed_serverless_account_key().as_deref(),
                Some("openai-api")
            );
            assert!(app.startup_oauth_account_label().is_none());
        }
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity(2),
            },
            &mut remote,
        );
        app.handle_server_event(
            history(Some(ResolvedCredential::Oauth), Some("stale"), None),
            &mut remote,
        );
        assert_eq!(app.confirmed_serverless_account_key(), None);
        assert_eq!(app.remote_resolved_credential, None);
        assert_eq!(app.startup_oauth_account_label(), None);
        app.status_notice = None;
        assert!(app.handle_server_event(update(2, None), &mut remote));
        assert!(
            app.status_notice.is_none(),
            "same credential is not a new switch"
        );
        assert!(app.handle_server_event(update(2, Some("work")), &mut remote));
        app.handle_server_event(history(None, None, None), &mut remote);
        assert_eq!(
            app.confirmed_serverless_account_key().as_deref(),
            Some("openai:work")
        );
        let mut withdrawal = update(2, None);
        if let ServerEvent::TurnEvent { event, .. } = &mut withdrawal
            && let ServerEvent::ModelChanged {
                resolved_credential,
                ..
            } = event.as_mut()
        {
            *resolved_credential = None;
        }
        app.pending_automatic_failover_request_id = Some(91);
        app.remote_model_switch_in_flight = true;
        assert!(app.handle_server_event(withdrawal, &mut remote));
        assert!(app.remote_model_switch_in_flight);
        assert_eq!(app.pending_automatic_failover_request_id, Some(91));
        assert_eq!(app.remote_resolved_credential, None);
        assert_eq!(app.confirmed_serverless_account_key(), None);
        assert!(app.handle_server_event(update(2, Some("work")), &mut remote));
        app.observe_serving_route("openai".into(), "gpt-5.4", None);
        app.begin_remote_kv_cache_request(App::kv_cache_request_signature(&[], &[], "", ""));
        assert!(app.serving_route().is_none());
        assert_eq!(app.startup_oauth_account_label(), None);
        assert!(app.handle_server_event(update(2, None), &mut remote));
        app.handle_server_event(
            ServerEvent::TurnEvent {
                identity: identity(2),
                event: Box::new(ServerEvent::RetryRollback { attempt: 2, max: 3 }),
                usage_recovery: None,
            },
            &mut remote,
        );
        assert_eq!(app.remote_resolved_credential, None);
        assert_eq!(app.confirmed_serverless_account_key(), None);
        assert!(app.session.route_api_method.is_none());
    });
}
