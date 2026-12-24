// Purpose: Check usage and context when a remote attempt fails, retries silently or rolls back.
// Invariants: Failed attempts keep their usage, but their prompt never becomes the accepted context.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/attempt_retries.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/session_usage/open_call.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: tokio [test]
#[test]
fn live_api_cost_failed_remote_attempt_keeps_usage_not_provisional_context() {
    use crate::protocol::ServerEvent;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    for terminal in [
        ServerEvent::RetryRollback { attempt: 2, max: 3 },
        ServerEvent::Interrupted,
        ServerEvent::Error {
            id: 42,
            message: "provider failed hard".into(),
            retry_after_secs: None,
            server_resumes: false,
        },
    ] {
        for input in [75, 0] {
            let mut app = cache_accounting_openai_app();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            app.current_message_id = Some(42);
            app.is_processing = true;
            app.handle_server_event(corrected_report(200, 10), &mut remote);
            let original = app.last_api_completed.unwrap();
            app.handle_server_event(usage_kv_start(), &mut remote);
            app.handle_server_event(corrected_report(100, 6), &mut remote);
            app.handle_server_event(corrected_report(input, 5), &mut remote);
            assert_eq!(app.current_stream_context_tokens(), Some(input));
            app.handle_server_event(terminal.clone(), &mut remote);
            assert_eq!(app.info_widget_data().observed_context_tokens, Some(200));
            assert_eq!(app.cache_ttl_status().unwrap().cached_tokens, Some(200));
            assert_eq!(app.last_api_completed, Some(original));
            assert_eq!(
                app.kv_cache
                    .kv_cache_baseline
                    .as_ref()
                    .unwrap()
                    .completed_at,
                original
            );
            assert_eq!(
                app.token_accounting.cache_next_optimal_input_tokens,
                Some(200)
            );
            assert_eq!(app.total_session_tokens(), Some((200 + input, 15)));
            assert_eq!(app.cost.total_cost, 2e-9);
            assert_eq!(app.streaming_tokens(), (0, 0));
            if matches!(terminal, ServerEvent::RetryRollback { .. }) {
                app.handle_server_event(corrected_report(81, 4), &mut remote);
                assert_eq!(app.current_stream_context_tokens(), Some(81));
                assert_eq!(app.total_session_tokens(), Some((281 + input, 19)));
                let baseline = app.kv_cache.kv_cache_baseline.as_ref().unwrap();
                assert_eq!(baseline.signature.as_ref().unwrap().messages_hash, 3);
            }
        }
    }
}

#[test]
fn live_api_cost_usage_only_network_retry_keeps_the_last_accepted_prompt() {
    use crate::protocol::ServerEvent;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    for phase in [
        crate::message::ConnectionPhase::Retrying { attempt: 2, max: 3 }.to_string(),
        crate::network_retry::waiting_for_network_connection_phase("offline"),
    ] {
        for signature in [true, false] {
            let mut app = cache_accounting_openai_app();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            app.is_processing = true;
            app.handle_server_event(corrected_report(200, 10), &mut remote);
            let original = app.last_api_completed.unwrap();
            app.handle_server_event(usage_kv_start(), &mut remote);
            app.resume_streaming_tps();
            app.handle_server_event(corrected_report(100, 0), &mut remote);
            // Daemon recovery emits no RetryRollback if there is no draft,
            // and can send the retry phase both before and after backoff.
            for _ in 0..2 {
                app.handle_server_event(
                    ServerEvent::ConnectionPhase {
                        phase: phase.clone(),
                    },
                    &mut remote,
                );
                assert_eq!(app.current_stream_context_tokens(), Some(200));
                assert_eq!(app.last_api_completed, Some(original));
                assert_eq!(app.streaming_tokens(), (0, 0));
                assert!(app.streaming.streaming_tps_start.is_none());
                assert_eq!(app.total_session_tokens(), Some((300, 10)));
            }
            if signature {
                app.handle_server_event(usage_kv_start(), &mut remote);
            }
            app.handle_server_event(corrected_report(81, 4), &mut remote);
            app.handle_server_event(ServerEvent::Interrupted, &mut remote);
            assert_eq!(app.current_stream_context_tokens(), Some(200));
            assert_eq!(app.last_api_completed, Some(original));
            assert_eq!(app.cache_ttl_status().unwrap().cached_tokens, Some(200));
            assert_eq!(app.total_session_tokens(), Some((381, 14)));
            assert!((app.cost.total_cost - 3e-9).abs() < 1e-16);
        }
    }
}

#[test]
fn live_api_cost_remote_silent_retry_and_late_accepted_prompt_are_distinct() {
    use crate::protocol::ServerEvent;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut app = cache_accounting_openai_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.handle_server_event(corrected_report(200, 10), &mut remote);
    let original = app.last_api_completed;
    let end = || ServerEvent::MessageEnd { stop_reason: None };
    for signature in [true, false] {
        if signature {
            app.handle_server_event(usage_kv_start(), &mut remote);
        } else {
            app.mark_stream_usage_call_boundary();
        }
        app.handle_server_event(end(), &mut remote);
        assert_eq!(app.current_stream_context_tokens(), None);
        assert!(app.cost.tokens_partial());
        app.handle_server_event(
            ServerEvent::RetryRollback { attempt: 2, max: 3 },
            &mut remote,
        );
        assert_eq!(app.total_session_tokens(), Some((200, 10)));
        assert_eq!(app.current_stream_context_tokens(), Some(200));
        assert_eq!(app.last_api_completed, original);
        assert!(app.cost.price_available());
    }
    app.handle_server_event(end(), &mut remote);
    let mut late = corrected_report(250, 2);
    if let ServerEvent::TokenUsage {
        cache_read_input, ..
    } = &mut late
    {
        *cache_read_input = Some(150);
    }
    app.handle_server_event(late, &mut remote);
    assert_eq!(
        app.token_accounting.last_cache_optimal_input_tokens,
        Some(200)
    );
    app.handle_server_event(
        ServerEvent::ConnectionPhase {
            phase: crate::message::ConnectionPhase::Retrying { attempt: 2, max: 3 }.to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(ServerEvent::Interrupted, &mut remote);
    assert_eq!(app.current_stream_context_tokens(), Some(250));
    assert_eq!(app.total_session_tokens(), Some((450, 12)));
    assert_eq!(app.cost.total_cost, 2e-9);
}

#[test]
fn live_api_cost_silent_rollback_after_compaction_keeps_coverage_not_context() {
    use crate::protocol::ServerEvent;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _guard = rt.enter();
    let mut app = cache_accounting_openai_app();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.handle_server_event(corrected_report(200, 10), &mut remote);
    app.handle_server_event(usage_kv_start(), &mut remote);
    app.handle_server_event(ServerEvent::MessageEnd { stop_reason: None }, &mut remote);
    app.invalidate_kv_cache_after_compaction();
    app.handle_server_event(
        ServerEvent::RetryRollback { attempt: 2, max: 3 },
        &mut remote,
    );
    assert_eq!(app.current_stream_context_tokens(), None);
    assert!(app.cache_ttl_status().is_none());
    assert!(app.cost.price_available());
    assert_eq!(app.total_session_tokens(), Some((200, 10)));
}
