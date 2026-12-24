// Purpose: Check usage report attribution, model metadata, retries and opt-out.
// Invariants: Each measured attempt is reported once and an opted-out user sends nothing.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/usage_reports.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn usage_report_rejections_do_not_trip_the_process_breaker() {
    assert!(payload_is_breaker_exempt(
        &serde_json::json!({"event": "usage_report"})
    ));
    assert!(!payload_is_breaker_exempt(
        &serde_json::json!({"event": "session_end"})
    ));
    assert!(!payload_is_breaker_exempt(&serde_json::json!({})));
}

#[test]
fn usage_report_is_attributed_to_caller_session_not_global_slot() {
    let _guard = lock_telemetry_test_state();
    reset_session();
    // The global slot belongs to a different (most recently created) agent,
    // as happens when a swarm worker is constructed in a shared server.
    begin_session_with_mode("claude", "claude-opus-5", None, false);
    reports::check_caller_session();
    reset_session();
}

#[test]
fn usage_report_preserves_requested_alias_and_observed_resolution() {
    let _guard = lock_empty_capture();
    reports::check_resolution();
}

#[test]
fn usage_report_bounds_requested_and_effective_model_by_utf8_bytes() {
    let _guard = lock_empty_capture();
    reports::check_model_bounds();
}

#[test]
fn usage_report_falls_back_to_global_session_and_skips_zero_usage() {
    let _guard = lock_telemetry_test_state();
    reset_session();
    begin_session_with_mode("openai", "gpt-5.6-luna", None, false);
    reports::check_global_fallback();
    reset_session();
}

#[test]
fn simple_completion_usage_prefers_observed_request_metadata() {
    let _guard = lock_empty_capture();
    reports::check_observed_metadata();
}

#[test]
fn simple_completion_retries_report_each_measured_attempt_once() {
    let _guard = lock_telemetry_test_state();
    for (provider, fresh_input, total) in [("openrouter", 30, 100), ("claude", 100, 170)] {
        let mut usage = jcode_provider_core::SimpleCompletionUsage {
            request_provider: Some(provider.into()),
            requested_model: Some("alias".into()),
            resolved_model: Some("first".into()),
            ..Default::default()
        };
        usage.observe_cumulative(Some(100), None, Some(60), Some(10));
        usage.rollback_attempt();
        usage.rollback_attempt(); // No measurements during setup.
        usage.observe_cumulative(Some(0), None, None, None);
        usage.rollback_attempt(); // All-zero reports are not spend.
        usage.observe_cumulative(Some(9), Some(4), None, None);
        let session = Some("retry-session");
        for failed in [false, true] {
            TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
            let mut usage = usage.clone();
            if failed {
                // Even a terminal failure before usage must keep both earlier attempts.
                usage.rollback_attempt();
                assert!(usage.is_empty());
                let error = anyhow::Error::new(jcode_provider_core::SimpleCompletionError::new(
                    anyhow::anyhow!("private error"),
                    usage,
                    provider.into(),
                    "alias".into(),
                ))
                .context("caller context");
                record_simple_completion_failure_usage(session, UsageSource::Sidecar, &error);
            } else {
                record_simple_completion_usage(
                    session,
                    "fallback",
                    "fallback-model",
                    UsageSource::Compaction,
                    usage,
                );
            }
            let reports = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
            assert_eq!(reports.len(), 2);
            assert_ne!(reports[0]["event_id"], reports[1]["event_id"]);
            let source = if failed { "sidecar" } else { "compaction" };
            for report in &reports {
                assert_eq!(report["provider"], provider);
                assert_eq!(report["session_id"], "retry-session");
                assert_eq!(report["source"], source);
                assert_eq!(report["requested_model"], "alias");
                assert_eq!(report["responses"], 1);
            }
            assert_eq!(reports[0]["resolved_model"], "first");
            assert_eq!(reports[0]["input_tokens"], fresh_input);
            assert_eq!(reports[0]["cache_read_input_tokens"], 60);
            assert_eq!(reports[0]["cache_creation_input_tokens"], 10);
            assert_eq!(reports[0]["total_tokens"], total);
            assert!(reports[1].get("resolved_model").is_none());
            assert_eq!(reports[1]["model"], "alias");
            assert_eq!(reports[1]["input_tokens"], 9);
            assert_eq!(reports[1]["output_tokens"], 4);
            assert_eq!(reports[1]["total_tokens"], 13);
        }
    }
}

#[test]
fn simple_completion_failure_reports_only_observed_usage() {
    let _guard = lock_empty_capture();
    reports::check_failure_metadata();
}

#[test]
fn usage_report_respects_opt_out() {
    let _guard = lock_empty_capture();
    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");
    reports::emit_usage();
    jcode_core::env::remove_var("JCODE_NO_TELEMETRY");
    assert!(
        TEST_EMITTED_PAYLOADS
            .lock()
            .unwrap()
            .iter()
            .all(|payload| payload["event"] != "usage_report")
    );
}
