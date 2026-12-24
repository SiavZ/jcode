// Purpose: Serialize process-global tests, restore environment state and construct representative wire events.
// Invariants: Use one mutex for all home and opt-out overrides and retain full lifecycle serialization expectations.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-telemetry-core/src/tests/desktop_events.rs
// ├── crates/jcode-telemetry-core/src/tests/usage_reports.rs
// └── crates/jcode-telemetry-core/src/tests_additional_tests.rs
use super::*;
use std::{
    ffi::OsString,
    sync::{Mutex, MutexGuard, OnceLock},
};

pub(super) fn session_start() -> SessionStartEvent {
    SessionStartEvent {
        event_id: "event-1".to_string(),
        id: "test-uuid".to_string(),
        session_id: "session-1".to_string(),
        event: "session_start",
        version: "0.6.1".to_string(),
        os: "linux",
        arch: "x86_64",
        provider_start: "claude".to_string(),
        model_start: "claude-sonnet-4".to_string(),
        resumed_session: true,
        session_start_hour_utc: 13,
        session_start_weekday_utc: 2,
        previous_session_gap_secs: Some(3600),
        sessions_started_24h: 3,
        sessions_started_7d: 8,
        active_sessions_at_start: 2,
        other_active_sessions_at_start: 1,
        schema_version: TELEMETRY_SCHEMA_VERSION,
        build_channel: "release".to_string(),
        is_git_checkout: false,
        is_ci: false,
        ran_from_cargo: false,
    }
}

pub(super) fn session_end() -> SessionLifecycleEvent {
    SessionLifecycleEvent {
        event_id: "event-2".to_string(),
        id: "test-uuid".to_string(),
        session_id: "session-2".to_string(),
        event: "session_end",
        version: "0.6.1".to_string(),
        os: "linux",
        arch: "x86_64",
        provider_start: "claude".to_string(),
        provider_end: "openrouter".to_string(),
        model_start: "claude-sonnet-4-20250514".to_string(),
        model_end: "anthropic/claude-sonnet-4".to_string(),
        provider_switches: 1,
        model_switches: 2,
        duration_mins: 45,
        duration_secs: 2700,
        turns: 23,
        had_user_prompt: true,
        had_assistant_response: true,
        assistant_responses: 3,
        first_assistant_response_ms: Some(1200),
        first_tool_call_ms: Some(900),
        first_tool_success_ms: Some(1500),
        first_file_edit_ms: Some(2200),
        first_test_pass_ms: Some(4100),
        tool_calls: 4,
        tool_failures: 1,
        executed_tool_calls: 5,
        executed_tool_successes: 4,
        executed_tool_failures: 1,
        tool_latency_total_ms: 3200,
        tool_latency_max_ms: 1400,
        file_write_calls: 2,
        tests_run: 1,
        tests_passed: 1,
        input_tokens: 1234,
        output_tokens: 567,
        cache_read_input_tokens: 890,
        cache_creation_input_tokens: 12,
        total_tokens: 2703,
        feature_memory_used: true,
        feature_swarm_used: false,
        feature_web_used: true,
        feature_email_used: false,
        feature_mcp_used: true,
        feature_side_panel_used: true,
        feature_goal_used: false,
        feature_selfdev_used: false,
        feature_background_used: false,
        feature_subagent_used: true,
        feature_todo_used: false,
        unique_mcp_servers: 2,
        session_success: true,
        abandoned_before_response: false,
        session_stop_reason: "completed_successfully",
        agent_role: "foreground",
        parent_session_id: None,
        agent_active_ms_total: 180_000,
        agent_model_ms_total: 120_000,
        agent_tool_ms_total: 60_000,
        session_idle_ms_total: 30_000,
        agent_blocked_ms_total: 0,
        time_to_first_agent_action_ms: Some(900),
        time_to_first_useful_action_ms: Some(1500),
        spawned_agent_count: 3,
        background_task_count: 1,
        background_task_completed_count: 1,
        subagent_task_count: 1,
        subagent_success_count: 1,
        swarm_task_count: 1,
        swarm_success_count: 0,
        user_cancelled_count: 1,
        transport_https: 2,
        transport_persistent_ws_fresh: 1,
        transport_persistent_ws_reuse: 5,
        transport_cli_subprocess: 0,
        transport_native_http2: 0,
        transport_other: 0,
        tool_cat_read_search: 2,
        tool_cat_write: 2,
        tool_cat_shell: 1,
        tool_cat_web: 1,
        tool_cat_memory: 1,
        tool_cat_subagent: 1,
        tool_cat_swarm: 0,
        tool_cat_email: 0,
        tool_cat_side_panel: 1,
        tool_cat_goal: 0,
        tool_cat_mcp: 1,
        tool_cat_other: 0,
        tool_cat_todo: 0,
        todo_gate_ownership_count: 0,
        todo_gate_feedback_loop_count: 0,
        todo_gate_alignment_count: 0,
        todo_gate_intent_count: 0,
        todo_gate_completion_count: 0,
        todo_gate_spike_count: 0,
        command_login_used: false,
        command_model_used: true,
        command_usage_used: false,
        command_resume_used: false,
        command_memory_used: true,
        command_swarm_used: false,
        command_goal_used: false,
        command_selfdev_used: false,
        command_feedback_used: false,
        command_other_used: false,
        workflow_chat_only: false,
        workflow_coding_used: true,
        workflow_research_used: true,
        workflow_tests_used: true,
        workflow_background_used: false,
        workflow_subagent_used: true,
        workflow_swarm_used: false,
        project_repo_present: true,
        project_lang_rust: true,
        project_lang_js_ts: false,
        project_lang_python: false,
        project_lang_go: false,
        project_lang_markdown: true,
        project_lang_mixed: true,
        days_since_install: Some(12),
        active_days_7d: 4,
        active_days_30d: 9,
        session_start_hour_utc: 13,
        session_start_weekday_utc: 2,
        session_end_hour_utc: 14,
        session_end_weekday_utc: 2,
        previous_session_gap_secs: Some(1800),
        sessions_started_24h: 5,
        sessions_started_7d: 12,
        active_sessions_at_start: 2,
        other_active_sessions_at_start: 1,
        max_concurrent_sessions: 3,
        multi_sessioned: true,
        resumed_session: false,
        end_reason: "normal_exit",
        schema_version: TELEMETRY_SCHEMA_VERSION,
        build_channel: "release".to_string(),
        is_git_checkout: false,
        is_ci: false,
        ran_from_cargo: false,
        errors: ErrorCounts {
            provider_timeout: 2,
            auth_failed: 0,
            tool_error: 1,
            mcp_error: 0,
            rate_limited: 0,
        },
    }
}

pub(super) fn onboarding_step() -> OnboardingStepEvent {
    OnboardingStepEvent {
        event_id: "event-3".to_string(),
        id: "test-uuid".to_string(),
        session_id: None,
        event: "onboarding_step",
        version: "0.6.1".to_string(),
        os: "linux",
        arch: "x86_64",
        step: "auth_failed",
        auth_provider: Some("openai".to_string()),
        auth_method: Some("oauth".to_string()),
        auth_failure_reason: Some("callback_timeout".to_string()),
        milestone_elapsed_ms: Some(1234),
        schema_version: TELEMETRY_SCHEMA_VERSION,
        build_channel: "release".to_string(),
        is_git_checkout: false,
        is_ci: false,
        ran_from_cargo: false,
    }
}

// All of these tests mutate process-global state: the env-var opt-out tests
// flip `JCODE_NO_TELEMETRY` / `DO_NOT_TRACK`, while the session tests drive the
// global `SESSION_STATE`. They must be serialized against *each other* with a
// single shared lock. Using two separate locks previously let an env test
// disable telemetry (`is_enabled() == false`) while a session test was calling
// `begin_session_with_mode`, which then returned early and left `SESSION_STATE`
// as `None`; the session test's `expect(...)` panicked while holding the
// `SESSION_STATE` lock and poisoned it, cascading into `PoisonError` failures
// in every other session test.
pub(super) struct TestEnvironment {
    _home: tempfile::TempDir,
    previous_home: Option<OsString>,
    previous_no_telemetry: Option<OsString>,
    previous_do_not_track: Option<OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for TestEnvironment {
    fn drop(&mut self) {
        restore_env_var("JCODE_HOME", self.previous_home.take());
        restore_env_var("JCODE_NO_TELEMETRY", self.previous_no_telemetry.take());
        restore_env_var("DO_NOT_TRACK", self.previous_do_not_track.take());
    }
}

fn restore_env_var(key: &str, value: Option<OsString>) {
    if let Some(value) = value {
        jcode_core::env::set_var(key, value);
    } else {
        jcode_core::env::remove_var(key);
    }
}

pub(super) fn global_test_lock() -> TestEnvironment {
    static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let lock = TEST_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let home = tempfile::tempdir().expect("create isolated telemetry test home");
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let previous_no_telemetry = jcode_env::var_os("JCODE_NO_TELEMETRY");
    let previous_do_not_track = jcode_env::var_os("DO_NOT_TRACK");
    jcode_core::env::set_var("JCODE_HOME", home.path());
    jcode_core::env::remove_var("JCODE_NO_TELEMETRY");
    jcode_core::env::remove_var("DO_NOT_TRACK");

    TestEnvironment {
        _home: home,
        previous_home,
        previous_no_telemetry,
        previous_do_not_track,
        _lock: lock,
    }
}

pub(super) fn lock_test_env() -> TestEnvironment {
    global_test_lock()
}

pub(super) fn lock_telemetry_test_state() -> TestEnvironment {
    global_test_lock()
}

pub(super) fn assert_lifecycle_fields(json: Value) {
    assert_eq!(json["assistant_responses"], 3);
    assert_eq!(json["duration_secs"], 2700);
    assert_eq!(json["executed_tool_calls"], 5);
    assert_eq!(json["transport_https"], 2);
    assert_eq!(json["tool_cat_write"], 2);
    assert_eq!(json["workflow_coding_used"], true);
    assert_eq!(json["active_days_30d"], 9);
    assert_eq!(json["transport_persistent_ws_reuse"], 5);
    assert_eq!(json["multi_sessioned"], true);
    assert_eq!(json["end_reason"], "normal_exit");
    assert_eq!(json["input_tokens"], 1234);
    assert_eq!(json["output_tokens"], 567);
    assert_eq!(json["cache_read_input_tokens"], 890);
    assert_eq!(json["cache_creation_input_tokens"], 12);
    assert_eq!(json["total_tokens"], 2703);
    assert_eq!(json["errors"]["provider_timeout"], 2);
    assert_eq!(json["session_stop_reason"], "completed_successfully");
    assert_eq!(json["agent_active_ms_total"], 180_000);
    assert_eq!(json["time_to_first_useful_action_ms"], 1500);
    assert_eq!(json["subagent_task_count"], 1);
    assert_eq!(json["user_cancelled_count"], 1);
}

pub(super) fn with_install_home(check: fn()) {
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    jcode_core::env::set_var("JCODE_HOME", temp.path());
    check();
    if let Some(prev_home) = prev_home {
        jcode_core::env::set_var("JCODE_HOME", prev_home);
    } else {
        jcode_core::env::remove_var("JCODE_HOME");
    }
}

pub(super) fn reset_session() {
    if let Ok(mut session) = SESSION_STATE.lock() {
        *session = None;
    }
}

pub(super) fn emitted_events() -> Vec<Value> {
    TEST_EMITTED_PAYLOADS.lock().unwrap().clone()
}

pub(super) fn start_test_session() {
    reset_session();
    begin_session_with_mode("openai", "gpt-5.4", None, false);
}

pub(super) fn lock_empty_capture() -> TestEnvironment {
    let guard = lock_telemetry_test_state();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    guard
}
