// Purpose: Check that corrected usage snapshots reprice the open call and settle it at the request boundary.
// Invariants: Stale turns are ignored and a settled call is never charged again.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-base/src/provider_activity.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-protocol/src/usage.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn live_api_cost_corrected_snapshots_replace_tokens_cache_tps_and_price() {
    use crate::protocol::{
        ServerEvent,
        UsagePricingStatus::{Metered, Partial},
    };
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut app = cache_accounting_openai_app();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let report = |input, output, read, pricing, response_only| ServerEvent::TokenUsage {
            input,
            output,
            response_only,
            prompt_tokens: (pricing != Partial).then_some(input),
            cache_read_input: read,
            cache_creation_input: None,
            cache_write_ttls: None,
            pricing: Some(pricing),
            effective_budget: None,
        };
        let first = Metered { nanos: 125_000_000 };
        app.resume_streaming_tps();
        app.streaming.streaming_tps_start = Some(Instant::now() - Duration::from_secs(2));
        app.handle_server_event(report(100, 20, Some(50), first, false), &mut remote);
        app.begin_remote_kv_cache_request(App::kv_cache_request_signature(&[], &[], "system", ""));
        remote.reset_call_output_tokens_seen();
        app.resume_streaming_tps();
        app.handle_server_event(report(200, 80, Some(150), first, false), &mut remote);
        assert_eq!(app.cost.total_cost, 0.25);
        for _ in 0..2 {
            app.handle_server_event(
                report(40, 7, None, Metered { nanos: 0 }, false),
                &mut remote,
            );
            assert_eq!(app.observed_session_tokens(), (140, 27));
            assert_eq!(app.token_accounting.total_cache_read_tokens, 50);
            assert_eq!(app.token_accounting.total_cache_reported_input_tokens, 100);
            assert_eq!(app.token_accounting.total_cache_prompt_tokens, 100);
            assert_eq!(app.streaming.streaming_cache_read_tokens, None);
            assert_eq!(app.streaming.streaming_tps_observed_output_tokens, 27);
            assert!(app.compute_streaming_tps().is_some());
            assert_eq!(app.cost.total_cost, 0.125);
        }
        app.handle_server_event(report(0, 0, None, Partial, false), &mut remote);
        assert_eq!(app.observed_session_tokens(), (100, 20));
        assert_eq!(app.compute_streaming_tps(), None);
        assert!(app.cost.tokens_partial());
        app.handle_server_event(report(30, 3, Some(5), first, false), &mut remote);
        assert_eq!(app.total_session_tokens(), Some((130, 23)));
        assert_eq!(app.cost.total_cost, 0.25);
        app.handle_server_event(report(30, 3, Some(5), first, true), &mut remote);
        assert_eq!(app.cost.total_cost, 0.125);
        assert_eq!(app.response_api_value(), Some(0.125));
        assert_eq!(app.total_session_tokens(), None);
        assert_eq!(app.compute_streaming_tps(), None);
        assert!(!app.build_turn_footer(None).unwrap().contains("tps"));
        app.mark_stream_usage_call_boundary();
        app.handle_server_event(report(10, 2, None, first, false), &mut remote);
        assert_eq!(app.compute_streaming_tps(), None);
        app.reset_streaming_tps();
        assert!(!app.streaming.streaming_tps_incomplete);
    });
}

#[test]
fn live_api_cost_reprices_late_cache_and_settles_only_at_request_boundaries() {
    use crate::protocol::ServerEvent;
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_model = Some("gpt-5.4".into());
        app.current_message_id = Some(42);
        app.is_processing = true;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        // 10k prompt + 1k output. The provider only classifies the cached
        // part of the prompt after MessageEnd, with another 1k output.
        app.handle_server_event(live_cost_report(10_000, 1_000, None, None), &mut remote);
        assert!((app.cost.total_cost - 0.040).abs() < 1e-6);
        app.handle_server_event(ServerEvent::MessageEnd { stop_reason: None }, &mut remote);
        app.handle_server_event(ServerEvent::Done { id: 41 }, &mut remote);
        for _ in 0..2 {
            app.handle_server_event(
                live_cost_report(10_000, 2_000, Some(8_000), None),
                &mut remote,
            );
            assert!((app.cost.total_cost - 0.037).abs() < 1e-6);
        }
        app.note_output_for_cost(&"word".repeat(100));
        app.handle_server_event(live_cost_report(10_000, 1_000, Some(0), None), &mut remote);
        app.handle_server_event(live_cost_report(0, 0, None, None), &mut remote);
        assert!((app.cost.total_cost - 0.037).abs() < 1e-6);
        assert_eq!(app.streaming.response_output.unreported_bytes, 400);
        app.handle_compaction_event(crate::compaction::CompactionEvent {
            trigger: "semantic".into(),
            pre_tokens: Some(10_000),
            post_tokens: Some(1_000),
            tokens_saved: None,
            duration_ms: None,
            messages_dropped: None,
            messages_compacted: Some(10),
            summary_chars: Some(100),
            active_messages: Some(3),
        });
        // Output-only update on the *same* call, even after compaction.
        app.handle_server_event(live_cost_report(0, 3_000, None, None), &mut remote);
        assert!((app.cost.total_cost - 0.052).abs() < 1e-6);
        assert_eq!(app.token_accounting.total_input_tokens, 10_000);
        assert_eq!(app.token_accounting.total_output_tokens, 3_000);
        assert_eq!(app.token_accounting.total_cache_read_tokens, 8_000);
        assert!(app.kv_cache.kv_cache_baseline.is_none());
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());

        app.begin_remote_kv_cache_request(App::kv_cache_request_signature(&[], &[], "system", ""));
        // No cache read carried over. Late OpenAI writes replace fresh input
        // at 1.25x rather than adding another 1.25x to the full price.
        app.handle_server_event(live_cost_report(4_000, 1_000, None, None), &mut remote);
        assert!((app.cost.total_cost - 0.077).abs() < 1e-6);
        app.handle_server_event(
            live_cost_report(4_000, 1_000, None, Some(2_000)),
            &mut remote,
        );
        assert!((app.cost.total_cost - 0.07825).abs() < 1e-6);
        app.note_output_for_cost(&"word".repeat(100));
        app.handle_server_event(ServerEvent::Done { id: 42 }, &mut remote);
        app.handle_server_event(live_cost_report(4_000, 2_000, None, None), &mut remote);
        app.handle_server_event(ServerEvent::Done { id: 42 }, &mut remote);
        assert!(app.cost.remote_call.closed);
        assert!((app.cost.total_cost - 0.07825).abs() < 1e-6);
        drop(app);
        // The native transport owns this charge, not an attached client.
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}

#[test]
fn live_api_cost_keeps_history_and_rounds_only_the_latest_report() {
    use crate::protocol::{ServerEvent, TokenUsageTotals};
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let history = || {
            let mut event = delta_history_event("ses_live_usage", vec![], None);
            if let ServerEvent::History {
                provider_name,
                provider_model,
                resolved_credential,
                token_usage_totals,
                ..
            } = &mut event
            {
                *provider_name = Some("openai".into());
                *provider_model = Some("gpt-5.4".into());
                *resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
                *token_usage_totals = Some(TokenUsageTotals {
                    messages_with_token_usage: 10,
                    cache_prompt_tokens: Some(0),
                    metered_cost_nanos: Some(100_000_000_000),
                    input_tokens: 40_000_000,
                    ..Default::default()
                });
            }
            event
        };
        app.handle_server_event(history(), &mut remote);
        assert_eq!(app.cost.total_cost, 100.0);
        app.is_processing = true;
        app.current_message_id = Some(42);
        for output in 1_000..=2_000 {
            app.handle_server_event(live_cost_report(10_000, output, None, None), &mut remote);
        }
        assert_eq!(format!("{:.4}", app.cost.total_cost), "100.0550");
        app.handle_server_event(history(), &mut remote);
        assert_eq!(format!("{:.4}", app.cost.total_cost), "100.0550");
        app.handle_server_event(
            live_cost_report(10_000, 3_000, Some(8_000), None),
            &mut remote,
        );
        assert_eq!(format!("{:.4}", app.cost.total_cost), "100.0520");
        assert_eq!(app.token_accounting.total_input_tokens, 10_000);
        assert_eq!(app.token_accounting.total_output_tokens, 3_000);
        drop(app);
        // The native transport owns this charge, not an attached client.
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}

#[test]
fn live_api_cost_ignores_stale_turns_and_never_rebills_on_exit() {
    use crate::protocol::{ServerEvent, TurnIdentity};
    with_temp_jcode_home(|| {
        let mut app = cache_accounting_openai_app();
        app.remote_provider_model = Some("gpt-5.4".into());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        let identity = |turn_id| TurnIdentity {
            runtime_generation: "live".into(),
            turn_id,
        };
        let scoped = |turn_id, event| ServerEvent::TurnEvent {
            identity: identity(turn_id),
            event: Box::new(event),
            usage_recovery: None,
        };
        for event in [
            ServerEvent::TurnStarted {
                identity: identity(1),
            },
            scoped(1, live_cost_report(10_000, 1_000, None, None)),
            scoped(
                1,
                ServerEvent::Error {
                    id: 1,
                    message: "provider failed".into(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            ),
            ServerEvent::TurnStarted {
                identity: identity(2),
            },
            scoped(2, live_cost_report(0, 1_000, None, None)),
            scoped(1, live_cost_report(10_000, 9_000, None, None)),
            live_cost_report(10_000, 9_000, None, None),
            ServerEvent::TurnStarted {
                identity: identity(2),
            },
            scoped(2, live_cost_report(0, 1_000, None, None)),
        ] {
            app.handle_server_event(event, &mut remote);
        }
        app.note_output_for_cost(&"word".repeat(100));
        assert!((app.cost.total_cost - 0.055).abs() < 1e-6);
        drop(app);
        // The native transport owns this charge, not an attached client.
        assert!(crate::provider_activity::spend_snapshot("openai:api-key").is_none());
    });
}
