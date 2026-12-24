// Purpose: Check prices that come from saved receipts in the footer, History and the usage card.
// Invariants: Free, tiny, missing and incomplete costs stay distinct. History totals replace previews.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/live_api_cost/receipt_history.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-base/src/provider_activity_oauth.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/usage.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: tokio [test]
#[test]
fn receipt_history_footer_keeps_free_tiny_and_incomplete_distinct() {
    use crate::protocol::UsagePricingStatus::{Metered, Partial, Unpriced};
    let mut app = create_test_app();
    app.cost.remote_call.prompt_tokens = Some(0);
    for (status, expected) in [
        (Metered { nanos: 0 }, "↑0 ↓0 · $0 at API rates"),
        (Metered { nanos: 1 }, "↑0 ↓0 · <$0.0001 at API rates"),
        (Unpriced, "↑0 ↓0 · unpriced"),
        (Partial, "partial usage"),
    ] {
        app.cost.remote_call.pricing = Some(status);
        assert_eq!(app.build_turn_footer(None).as_deref(), Some(expected));
    }
    app.cost.remote_call.pricing = Some(Unpriced);
    app.cost.remote_call.prompt_tokens = Some(150);
    app.streaming.streaming_input_tokens = 50;
    assert!(app.build_turn_footer(None).unwrap().starts_with("↑150 ↓0"));
    app.add_live_tokens(0, 0);
    assert_eq!(app.total_session_tokens(), Some((0, 0)));
    app.add_live_tokens(1, 0);
    app.add_live_tokens(u64::MAX, 0);
    assert_eq!(app.total_session_tokens(), None);
}

#[test]
fn receipt_history_replaces_previews_and_separates_missing_from_free() {
    use crate::protocol::{
        ServerEvent,
        UsagePricingStatus::{Metered, Partial, Unpriced},
    };
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_model = Some("gpt-5.4".into());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let report = |input, output, pricing| ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input,
            output,
            pricing,
            cache_read_input: None,
            cache_creation_input: None,
            cache_write_ttls: None,
            effective_budget: None,
        };
        app.handle_server_event(report(0, 50, Some(Partial)), &mut remote);
        assert!(app.cost.tokens_partial());
        assert!(!app.info_widget_data().usage_info.unwrap().available);
        assert_eq!(app.response_api_value(), None);
        app.handle_server_event(report(200, 50, None), &mut remote);
        assert!(app.cost.total_cost > 0.0);
        app.handle_server_event(ServerEvent::MessageEnd { stop_reason: None }, &mut remote);
        for _ in 0..2 {
            app.handle_server_event(
                report(200, 50, Some(Metered { nanos: 150_000_000 })),
                &mut remote,
            );
            assert_eq!(app.cost.total_cost, 0.15);
            assert_eq!(app.response_api_value(), Some(0.15));
            assert_eq!(app.total_session_tokens(), Some((200, 50)));
        }
        app.handle_server_event(report(200, 50, Some(Unpriced)), &mut remote);
        assert_eq!(app.cost.total_cost, 0.0);
        assert_eq!(app.response_api_value(), None);
        assert!(cache_accounting_stats(&mut app).contains("total_cost_usd: unknown"));
        app.handle_server_event(report(200, 50, Some(Metered { nanos: 0 })), &mut remote);
        assert_eq!(app.response_api_value(), Some(0.0));
        assert!(app.info_widget_data().usage_info.unwrap().available);
        app.mark_stream_usage_call_boundary();
        app.handle_server_event(ServerEvent::MessageEnd { stop_reason: None }, &mut remote);
        assert!(app.cost.tokens_partial());
        app.handle_server_event(report(0, 0, Some(Metered { nanos: 0 })), &mut remote);
        assert!(!app.cost.tokens_partial());
        assert!(app.info_widget_data().usage_info.unwrap().available);
        app.mark_stream_usage_call_boundary();
        app.handle_server_event(ServerEvent::MessageEnd { stop_reason: None }, &mut remote);
        app.mark_stream_usage_call_boundary();
        app.handle_server_event(report(8, 3, Some(Metered { nanos: 130 })), &mut remote);
        assert!(app.cost.tokens_partial() && app.cost.incomplete);
        assert!(!app.info_widget_data().usage_info.unwrap().available);
        assert_eq!(app.total_session_tokens(), None);
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}

#[test]
fn receipt_history_delta_is_a_full_snapshot_not_a_new_charge() {
    use crate::protocol::{ServerEvent, TokenUsageTotals, UsagePricingStatus};
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let id = "ses_receipt";
        app.remote_session_id = Some(id.into());
        app.advertised_history_base = Some(crate::tui::app::AdvertisedHistoryBase {
            session_id: id.into(),
            base: crate::protocol::HistoryBase {
                count: 1,
                fingerprint: 0,
                images_fingerprint: None,
                recent_messages: None,
            },
            prefix: Some(vec![DisplayMessage::assistant("old")]),
            images: None,
        });
        let totals = TokenUsageTotals {
            messages_with_token_usage: 2,
            input_tokens: 51,
            output_tokens: 3,
            cache_reported_input_tokens: 1,
            cache_prompt_tokens: Some(100),
            cache_read_input_tokens: 99,
            metered_cost_nanos: Some(125_000_000),
            ..Default::default()
        };
        let history = |base| {
            let mut e = delta_history_event(
                id,
                vec![crate::protocol::HistoryMessage {
                    role: "assistant".into(),
                    content: "new".into(),
                    tool_calls: None,
                    tool_data: None,
                    response_stats: None,
                }],
                base,
            );
            if let ServerEvent::History {
                token_usage_totals,
                total_tokens,
                provider_name,
                provider_model,
                resolved_credential,
                ..
            } = &mut e
            {
                *token_usage_totals = Some(totals);
                *total_tokens = Some((51, 3)); // previous raw input protocol
                *provider_name = Some("OpenAI".into());
                *provider_model = Some("unknown-alias".into());
                *resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
            }
            e
        };
        app.handle_server_event(history(Some(1)), &mut remote);
        assert_eq!(app.total_session_tokens(), Some((150, 3)));
        assert_eq!(app.cost.total_cost, 0.125);
        app.is_processing = true;
        app.current_message_id = Some(42);
        let live = |nanos| ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            input: 70,
            output: 5,
            cache_read_input: Some(50),
            cache_creation_input: None,
            cache_write_ttls: None,
            effective_budget: None,
            pricing: Some(UsagePricingStatus::Metered { nanos }),
        };
        app.handle_server_event(live(250_000_000), &mut remote);
        app.handle_server_event(history(None), &mut remote);
        app.handle_server_event(live(500_000_000), &mut remote);
        assert_eq!(app.total_session_tokens(), Some((220, 8)));
        assert_eq!(app.cost.total_cost, 0.625);
        let info = app.info_widget_data().usage_info.unwrap();
        assert_eq!((info.input_tokens, info.output_tokens), (220, 8));
        assert!(info.available && !info.tokens_partial);
        app.handle_server_event(delta_history_event("ses_new", vec![], None), &mut remote);
        assert_eq!(app.observed_session_tokens(), (0, 0));
        assert_eq!(app.total_session_tokens(), None);
        assert!(!app.cost.priced);
        assert_eq!(app.cost.total_cost, 0.0);
        assert!(app.cost.remote_call.usage.is_empty());
        assert!(app.remote_token_usage_totals.is_none());
    });
}

#[test]
fn usage_card_keeps_recorded_value_when_quota_check_fails() {
    with_temp_jcode_home(|| {
        crate::provider_activity::record_openai_oauth_usage_with_writes(
            "capture",
            "gpt-6.3-astra",
            None,
            Some(100_000),
            Some(2_000),
            Some(80_000),
            Some(15_000),
        );
        let mut report = crate::usage::ProviderUsage {
            provider_name: "OpenAI".into(),
            error: Some("Quota unavailable".into()),
            extra_info: crate::provider_activity::openai_oauth_usage_summary("capture"),
            ..Default::default()
        };
        report.extra_info.push(("Balance".into(), "stale".into()));
        let card = App::format_usage_provider_card(&report);
        assert!(card.contains("! Quota unavailable"));
        assert!(card.contains(": Today\t100,000 in"));
        assert!(card.contains(": Lifetime\t100,000 in"));
        assert_eq!(card.matches("$0.30 est.").count(), 2);
        assert!(!card.contains("stale"));
    });
}
