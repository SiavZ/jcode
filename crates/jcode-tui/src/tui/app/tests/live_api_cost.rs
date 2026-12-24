// Purpose: Check live prices by served model, speed and request size for local and hosted sessions.
// Invariants: Unknown models have no price. A hosted price needs local evidence, never an earlier credential.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-protocol/src/usage.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/completion_usage.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
include!("usage_snapshot_corrections.rs");

#[test]
fn live_api_cost_uses_served_model_granted_speed_and_request_size() {
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_model = Some("alias".into());
        app.remote_service_tier = Some("priority".into());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.observe_serving_route("openai".into(), "gpt-6.3-astra", None);
        app.handle_server_event(
            crate::protocol::ServerEvent::ServiceTierReported {
                requested: Some("priority".into()),
                tier: "default".into(),
            },
            &mut remote,
        );
        app.handle_server_event(
            live_cost_report(272_001, 1_000, Some(250_000), Some(20_000)),
            &mut remote,
        );
        assert!(
            (app.cost.total_cost - 0.692016).abs() < 1e-6,
            "{:?}",
            app.cost
        );
        assert!((app.response_api_value().unwrap() - 0.692016).abs() < 1e-6);
        app.mark_stream_usage_call_boundary();
        app.handle_server_event(
            live_cost_report(272_001, 1_000, Some(250_000), Some(20_000)),
            &mut remote,
        );
        assert!((app.cost.total_cost - 2.076048).abs() < 1e-6);
        drop(app);
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}

#[test]
fn live_api_cost_charges_only_the_current_messages_write_mix() {
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_name = Some("anthropic".into());
        app.remote_provider_model = Some("claude-sonnet-4-5".into());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let mut wire = serde_json::json!({
            "type":"tokens", "input":100, "output":5, "cache_read_input":20,
            "cache_creation_input":30, "cache_write_ttls":{"five_minutes":10,"one_hour":20}
        });
        app.handle_server_event(serde_json::from_value(wire.clone()).unwrap(), &mut remote);
        assert!(
            (app.cost.total_cost - 0.0005385).abs() < 1e-9,
            "{:?}",
            app.cost
        );
        assert!((app.response_api_value().unwrap() - 0.0005385).abs() < 1e-9);
        app.mark_stream_usage_call_boundary();
        wire.as_object_mut().unwrap().remove("cache_write_ttls");
        app.handle_server_event(serde_json::from_value(wire).unwrap(), &mut remote);
        assert!(app.cost.remote_call.unpriced);
        assert!(app.response_api_value().is_none());
    });
}

#[test]
fn live_api_cost_never_prices_unknown_ids_at_the_previous_or_a_generic_rate() {
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_model = Some("gpt-6.3-astra".into());
        app.cost
            .remote_call
            .usage
            .observe(Some(100_000), Some(1_000), None, None);
        app.reprice_remote_call();
        assert!((app.cost.total_cost - 0.84).abs() < 1e-6);
        app.remote_provider_model = Some("unpriced-future-model".into());
        app.reprice_remote_call();
        assert_eq!(app.cost.total_cost, 0.0);
        assert!(app.response_api_value().is_none());
        assert!(!app.info_widget_data().usage_info.unwrap().available);
    });
}

#[test]
fn serverless_live_api_cost_requires_local_evidence_and_never_a_prior_credential() {
    use crate::protocol::{
        ServerEvent, TurnIdentity,
        UsagePricingStatus::{Metered, Partial, Unpriced},
    };
    with_temp_jcode_home(|| {
        let _render = scroll_render_test_lock();
        let mut app = provisional_facts_app(HOSTED_IDENTITY_MODEL);
        app.remote_provider_name = Some("serverless".into());
        app.clear_remote_startup_phase();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 40)).unwrap();
        let identity = |turn_id| TurnIdentity {
            runtime_generation: "live".into(),
            turn_id,
        };
        let scoped = |turn, event| ServerEvent::TurnEvent {
            identity: identity(turn),
            event: Box::new(event),
            usage_recovery: None,
        };
        let model = || ServerEvent::UpstreamProvider {
            provider: "openai".into(),
            model: Some("gpt-5.4".into()),
            auth_method: None,
        };
        let report = |response_only, pricing| ServerEvent::TokenUsage {
            response_only,
            input: 1_000,
            output: 1_000,
            prompt_tokens: Some(1000),
            cache_read_input: None,
            cache_creation_input: None,
            pricing,
            cache_write_ttls: None,
            effective_budget: None,
        };
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity(1),
            },
            &mut remote,
        );
        app.handle_server_event(scoped(1, serverless_identity_event(0, None)), &mut remote);
        app.handle_server_event(scoped(1, model()), &mut remote);
        // A legacy daemon may send estimated counters. Even a matching
        // account and model do not establish the response's TTL or tier.
        app.handle_server_event(
            scoped(
                1,
                ServerEvent::TextDelta {
                    text: "word".repeat(100),
                },
            ),
            &mut remote,
        );
        app.handle_server_event(scoped(1, report(false, None)), &mut remote);
        assert_eq!(app.observed_session_tokens(), (0, 0));
        assert_eq!(app.streaming.response_output.estimated_output_cost(), 0.0);
        assert_eq!(app.response_api_value(), None);
        let frame = render_and_snap(&app, &mut terminal);
        let footer = frame.lines().last().unwrap();
        assert!(
            footer.contains("API key") && !footer.contains('$'),
            "{footer}"
        );
        // Model-only next turn: the previous API key used to settle $0.0175.
        app.handle_server_event(
            ServerEvent::TurnStarted {
                identity: identity(2),
            },
            &mut remote,
        );
        app.handle_server_event(scoped(2, model()), &mut remote);
        for (pricing, expected) in [
            (None, None),
            (Some(Metered { nanos: 123 }), Some(123.0 / 1e9)),
            (Some(Metered { nanos: 0 }), Some(0.0)),
            (Some(Unpriced), None),
            (Some(Partial), None),
        ] {
            app.handle_server_event(scoped(2, report(true, pricing)), &mut remote);
            assert_eq!(app.cost.remote_call.pricing, pricing);
            assert_eq!(app.response_api_value(), expected);
            assert_eq!(app.observed_session_tokens(), (1000, 1000));
            assert!(app.cost.tokens_partial() && !app.cost.price_available());
            assert_eq!(app.total_session_tokens(), None);
            assert_eq!(app.cost.total_cost, 0.0);
            let footer = app.build_turn_footer(None).unwrap();
            assert!(footer.contains("last response"), "{footer}");
            assert_eq!(footer.contains('$'), expected.is_some(), "{footer}");
            assert_eq!(footer.contains("unpriced"), pricing == Some(Unpriced));
        }
        app.handle_server_event(
            scoped(2, serverless_identity_event(0, Some("work"))),
            &mut remote,
        );
        let frame = render_and_snap(&app, &mut terminal);
        let footer = frame.lines().last().unwrap();
        assert!(
            footer.contains("OAuth") && !footer.contains('$'),
            "{footer}"
        );
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}

#[test]
fn direct_live_api_cost_drops_drafts_and_keeps_reported_calls() {
    use crate::protocol::ServerEvent;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("openai".into());
        app.remote_provider_model = Some("gpt-5.4".into());
        app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
        app.clear_remote_startup_phase();
        app.is_processing = true;
        app.current_message_id = Some(42);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let report = || ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 1_000,
            output: 1_000,
            cache_read_input: None,
            cache_creation_input: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
        };
        app.handle_server_event(report(), &mut remote);
        app.handle_server_event(
            ServerEvent::ReasoningDelta {
                text: "test".repeat(100),
            },
            &mut remote,
        );
        let info = app.info_widget_data().usage_info.unwrap();
        assert!((info.estimated_output_cost - 0.0015).abs() < 1e-6);
        assert!((info.total_cost - 0.0175).abs() < 1e-6);
        app.handle_server_event(
            ServerEvent::RetryRollback { attempt: 2, max: 3 },
            &mut remote,
        );
        assert_eq!(
            app.info_widget_data()
                .usage_info
                .unwrap()
                .estimated_output_cost,
            0.0
        );
        app.handle_server_event(report(), &mut remote);
        app.handle_server_event(report(), &mut remote);
        assert!((app.cost.total_cost - 0.035).abs() < 1e-6);
        app.begin_remote_kv_cache_request(App::kv_cache_request_signature(&[], &[], "system", ""));
        app.handle_server_event(report(), &mut remote);
        app.handle_server_event(
            ServerEvent::TextDelta {
                text: "tail".repeat(100),
            },
            &mut remote,
        );
        app.handle_server_event(ServerEvent::Done { id: 42 }, &mut remote);
        assert!(!app.is_processing);
        let info = app.info_widget_data().usage_info.unwrap();
        assert_eq!(info.estimated_output_cost, 0.0);
        assert!((info.total_cost - 0.0525).abs() < 1e-6);
        assert_eq!(info.output_tokens, 3_000);
        app.clear_live_usage_state();
        assert_eq!(app.cost.total_cost, 0.0);
    });
}

#[test]
fn local_live_api_cost_settles_split_reports_once_per_call() {
    with_temp_jcode_home(|| {
        let _env = EnvRestoreGuard::capture(["JCODE_RUNTIME_PROVIDER"]);
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", "openai-api");
        let mut app = create_named_provider_test_app("openai", "gpt-5.4");
        app.is_processing = true;
        let mut usage = jcode_provider_core::SimpleCompletionUsage::default();
        usage.observe(Some(1_000), None, None, None);
        app.preview_local_usage(&usage);
        app.note_output_for_cost(&"word".repeat(100));
        let info = app.info_widget_data().usage_info.unwrap();
        assert!((info.total_cost - 0.0025).abs() < 1e-6);
        assert!((info.estimated_output_cost - 0.0015).abs() < 1e-6);
        assert_eq!(app.cost.total_cost, 0.0);
        let mut observed = 0;
        for _ in 0..2 {
            usage.observe(None, Some(1_000), None, None);
            app.preview_local_usage(&usage);
            app.accumulate_streaming_output_tokens(1_000, &mut observed);
        }
        let info = app.info_widget_data().usage_info.unwrap();
        assert_eq!(info.estimated_output_cost, 0.0);
        assert!((info.total_cost - 0.0175).abs() < 1e-6);
        app.settle_local_call(&usage, true);
        app.streaming.response_output.reset();
        app.preview_local_usage(&usage);
        app.settle_local_call(&usage, true);
        app.note_output_for_cost("no provider usage on the final call");
        app.settle_local_call(&Default::default(), false);
        super::local::finish_turn(&mut app);
        assert!((app.cost.total_cost - 0.035).abs() < 1e-6);
        assert_eq!(app.token_accounting.total_input_tokens, 2_000);
        assert_eq!(app.token_accounting.total_output_tokens, 2_000);
    });
}

fn live_cost_report(
    input: u64,
    output: u64,
    read: Option<u64>,
    write: Option<u64>,
) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::TokenUsage {
        response_only: false,
        prompt_tokens: None,
        input,
        output,
        cache_read_input: read,
        cache_creation_input: write,
        pricing: None,
        cache_write_ttls: None,
        effective_budget: None,
    }
}

#[test]
fn local_live_api_cost_reprices_split_cache_without_rewinding_output() {
    with_temp_jcode_home(|| {
        let _env = EnvRestoreGuard::capture(["JCODE_RUNTIME_PROVIDER"]);
        crate::env::set_var("JCODE_RUNTIME_PROVIDER", "openai-api");
        let mut app = create_named_provider_test_app("openai", "gpt-5.4");
        let mut usage = jcode_provider_core::SimpleCompletionUsage::default();
        for (input, output, read, expected) in [
            (Some(10_000), Some(1_000), None, 0.040),
            (None, None, Some(8_000), 0.022),
            (None, Some(2_000), None, 0.037),
            (None, Some(1_000), Some(0), 0.037),
        ] {
            if super::misc_ui::observe_call_usage(&mut usage, input, output, read, None) {
                app.preview_local_usage(&usage);
            }
            assert!((app.streaming.response_output.pending_cost - expected).abs() < 1e-6);
        }
        app.settle_local_call(&usage, true);
        assert!((app.cost.total_cost - 0.037).abs() < 1e-6);
    });
}

include!("live_api_cost/receipt_history.rs");
include!("live_api_cost/call_settlement.rs");
