// Purpose: Arrange isolated session, consent, attribution, ownership and desktop cases under their original test names.
// Invariants: Hold the shared environment guard across each stateful case including its checks and cleanup.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/desktop_events.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/src/tests/preferences.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-telemetry-core/src/tests/tokens.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── crates/jcode-telemetry-core/src/tests/activity.rs
use super::*;
mod activity;
mod desktop_events;
mod fixtures;
mod ownership;
mod preferences;
mod reports;
mod todos;
use fixtures::*;

pub(super) static TEST_DELIVERY_MODES: Mutex<Vec<DeliveryMode>> = Mutex::new(Vec::new());

#[test]
fn record_turn_emits_prompt_submitted_immediately() {
    let _guard = lock_empty_capture();
    reset_session();
    begin_session_with_mode("openai", "gpt-test", None, false);

    record_turn();

    activity::assert_prompt_submitted();
    reset_session();
}

#[test]
fn telemetry_status_on_fresh_home_is_read_only() {
    let _guard = lock_test_env();

    preferences::check_fresh_status();
}

#[test]
fn telemetry_status_reads_an_existing_id_without_replacing_it() {
    let _guard = lock_test_env();
    let path = telemetry_id_path().expect("telemetry id path");
    write_private_file(&path, "existing-id\n");

    assert_eq!(status().telemetry_id.as_deref(), Some("existing-id"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "existing-id\n");
}

#[test]
fn telemetry_status_reports_marker_file_opt_out() {
    let _guard = lock_test_env();
    assert!(set_usage_telemetry_enabled(false));

    preferences::check_marker_status();
}

#[test]
fn environment_opt_out_takes_precedence_over_marker_file() {
    let _guard = lock_test_env();
    assert!(set_usage_telemetry_enabled(false));
    jcode_core::env::set_var("DO_NOT_TRACK", "1");

    preferences::check_environment_status();
}

#[test]
fn test_is_ci_detects_ci_env() {
    let _guard = lock_test_env();
    preferences::clear_ci_markers();
    assert!(
        !is_ci(),
        "expected non-CI baseline after clearing CI markers"
    );
    preferences::check_ci_overrides();
    assert!(!is_ci());
}

#[test]
fn test_error_counters() {
    let _guard = lock_telemetry_test_state();
    start_test_session();
    activity::check_error_buckets();
    reset_session();
}

#[test]
fn test_error_counter_caps_per_session() {
    let _guard = lock_telemetry_test_state();
    start_test_session();
    activity::check_error_cap();
    reset_session();
}

#[test]
fn test_error_counters_no_session_is_noop() {
    let _guard = lock_telemetry_test_state();
    // Errors recorded with no active session must not bump any counter that a
    // future session could observe (issue #394: counts drifting across the
    // session boundary).
    reset_session();
    activity::check_errors_before_start();
    reset_session();
}

#[test]
fn test_session_reason_labels() {
    assert_eq!(SessionEndReason::NormalExit.as_str(), "normal_exit");
    assert_eq!(SessionEndReason::Disconnect.as_str(), "disconnect");
}

#[test]
fn test_session_start_event_serialization() {
    let event = fixtures::session_start();
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["event"], "session_start");
    assert_eq!(json["resumed_session"], true);
    assert_eq!(json["session_id"], "session-1");
    assert_eq!(json["sessions_started_24h"], 3);
}

#[test]
fn test_session_end_event_serialization() {
    let event = fixtures::session_end();
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["event"], "session_end");
    fixtures::assert_lifecycle_fields(json);
}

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

#[test]
fn test_record_todo_tool_and_gates_aggregate_session_and_turn() {
    let _guard = lock_telemetry_test_state();
    start_test_session();
    activity::check_tool_gates();
    reset_session();
}

#[test]
fn test_record_connection_type_buckets_transport() {
    let _guard = lock_telemetry_test_state();
    start_test_session();
    activity::check_transports();
    reset_session();
}

#[test]
fn test_sanitize_telemetry_label_strips_ansi_and_controls() {
    assert_eq!(
        sanitize_telemetry_label("\u{1b}[1mclaude-opus-4-6\u{1b}[0m\n"),
        "claude-opus-4-6"
    );
}

#[test]
fn test_onboarding_step_event_serialization_includes_failure_reason() {
    let event = fixtures::onboarding_step();
    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["step"], "auth_failed");
    assert_eq!(json["auth_failure_reason"], "callback_timeout");
}

#[test]
fn test_onboarding_step_milestone_key_includes_provider_and_method() {
    assert_eq!(
        onboarding_step_milestone_key("auth_success", Some("jcode"), Some("API key")),
        "auth_success_jcode_api_key"
    );
    assert_eq!(
        onboarding_step_milestone_key("login_picker_opened", None, None),
        "login_picker_opened"
    );
}

#[test]
fn test_install_marker_tracks_current_telemetry_id() {
    let _guard = lock_test_env();
    with_install_home(preferences::check_install_identity);
}

#[test]
fn test_install_conversion_id_is_validated_and_consumed() {
    let _guard = lock_test_env();
    with_install_home(preferences::check_conversion_marker);
}

#[test]
fn test_attributed_install_bypasses_existing_install_marker() {
    let _guard = lock_test_env();
    with_install_home(preferences::check_attribution);
}

#[test]
fn test_install_conversion_id_is_removed_when_telemetry_is_disabled() {
    let _guard = lock_test_env();
    with_install_home(preferences::check_disabled_install);
}

#[test]
fn todo_session_aggregates_transitions_abandonment_and_high_water_mark() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "test");

    todos::check_transitions();
    *SESSION_STATE.lock().unwrap() = None;
}

#[test]
fn todo_session_with_zero_todos_emits_zero_numeric_state() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "test");
    todos::check_empty_snapshot();
    *SESSION_STATE.lock().unwrap() = None;
}

#[test]
fn todo_session_payload_has_no_unapproved_string_fields() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session(
        "provider text must not appear",
        "model text must not appear",
    );
    todos::check_string_fields();
    *SESSION_STATE.lock().unwrap() = None;
}

#[test]
fn todo_correlation_id_is_fresh_for_each_session() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "test");
    todos::check_fresh_correlation();
    *SESSION_STATE.lock().unwrap() = None;
}

#[test]
fn todo_telemetry_opt_out_emits_nothing() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");

    todos::check_disabled_session();
}

/// Regression: `begin_session` used to overwrite a live `SESSION_STATE`
/// without ending it, orphaning the previous `session_start`. That is why
/// only ~25% of release `session_start` events ever had a matching
/// `session_end`. Starting a second session must close the first.
#[test]
fn test_begin_session_closes_superseded_session() {
    let _guard = lock_telemetry_test_state();
    jcode_core::env::set_var("JCODE_TELEMETRY_DISABLED", "1");

    activity::check_session_replacement();

    jcode_core::env::remove_var("JCODE_TELEMETRY_DISABLED");
}

#[test]
fn test_superseded_reason_has_label() {
    assert_eq!(SessionEndReason::Superseded.as_str(), "superseded");
}

#[test]
fn superseded_session_queues_complete_lifecycle_without_blocking() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "first");
    record_turn();
    activity::check_superseded_delivery();
}

#[test]
fn process_shutdown_keeps_bounded_blocking_lifecycle_delivery() {
    let _guard = lock_telemetry_test_state();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "test");
    record_turn();
    TEST_DELIVERY_MODES.lock().unwrap().clear();
    end_session("test", "test");
    activity::assert_shutdown_delivery();
}

#[test]
fn concurrency_guard_emits_versioned_runtime_events_without_counting_legacy_tui_activity() {
    let _guard = lock_empty_capture();
    *SESSION_STATE.lock().unwrap() = None;
    ownership::finish_root_and_child();

    ownership::assert_runtime_counts();
}

#[test]
fn concurrency_guard_opt_out_is_inert_and_opt_out_after_start_still_releases_ownership() {
    let _guard = lock_empty_capture();
    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");
    ownership::check_consent_transition();
}

#[test]
fn concurrency_guard_paths_never_use_untrusted_session_ids() {
    let _guard = lock_telemetry_test_state();
    let home = storage::jcode_dir().unwrap();
    let escape = home.join("escaped");
    ownership::check_lease_names(home, escape);
}

#[test]
fn concurrency_guard_io_failure_omits_numbers_instead_of_fabricating_zero() {
    let _guard = lock_empty_capture();
    ownership::block_registry_directory();
    let mut session = begin_concurrency_session("unavailable", None);
    assert!(session.is_active());
    session.finish();
    ownership::assert_unavailable_counts();
}

#[test]
fn concurrent_first_sessions_share_one_persisted_install_id() {
    let _guard = lock_telemetry_test_state();
    let ids = ownership::concurrent_install_ids();
    assert!(ids.iter().all(|id| id == &ids[0]));
    assert_eq!(read_existing_id().as_ref(), Some(&ids[0]));
}

#[test]
fn concurrency_crash_lifecycle_does_not_emit_untrusted_legacy_counts() {
    let _guard = lock_empty_capture();
    *SESSION_STATE.lock().unwrap() = None;
    begin_session("test", "test");
    record_turn();
    record_crash("test", "test", SessionEndReason::Panic);
    ownership::assert_crash_fields();
}

#[test]
fn desktop_active_is_sent_once_per_utc_day_per_version() {
    let _guard = lock_test_env();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    desktop::record_desktop_active_on("0.5.0", "2026-10-10");
    desktop::record_desktop_active_on("0.5.0", "2026-10-10");
    desktop_events::check_active_days();
}

#[test]
fn desktop_upgrade_is_sent_only_on_version_change() {
    let _guard = lock_test_env();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    desktop::record_desktop_active_on("0.5.0", "2026-10-10");
    desktop_events::check_upgrades();
}

#[test]
fn desktop_telemetry_respects_opt_out() {
    let _guard = lock_test_env();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");
    record_desktop_active("0.5.0");
    record_desktop_update("0.5.0", "0.6.0", "portable", "failure", Some("download"));
    assert!(emitted_events().is_empty());
}

#[test]
fn desktop_update_sanitizes_tokens() {
    let _guard = lock_test_env();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    let long = "x".repeat(200);
    desktop_events::record_updates(long);
    desktop_events::assert_sanitized_tokens();
}

#[path = "tests_additional_tests.rs"]
mod additional_permanent_telemetry_statuses_trip_the_process_breaker;

#[path = "tests/account_consent.rs"]
mod account_consent;
mod tokens;
