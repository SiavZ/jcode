// Purpose: Expose telemetry entry points and hold the process session and turn state.
// Invariants: Keep mutable counters, including the session todo accumulator, scoped to the locked session.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib_project_profile.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/oauth_account.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/onboarding_trace.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/private_file.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/session_outcome.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/todo_state.rs
// ├── crates/jcode-telemetry-core/src/token_usage.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/events.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/response.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/server/client_completion.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/telemetry_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/todo_telemetry.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/memory/activity.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-telemetry-core/examples/concurrency_probe.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/session_outcome.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/ownership.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-telemetry-core/src/tests/usage_reports.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-telemetry-core/tests/session_creation_latency.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/oauth_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_sim.rs
// ├── src/cli/commands/todo_followup/gate_review.rs
// ├── src/cli/login.rs
// ├── src/cli/login/azure.rs
// ├── src/cli/login/claude_code_instance.rs
// ├── src/cli/login/gemini.rs
// ├── src/cli/login/google.rs
// ├── src/cli/login/openai_compatible.rs
// ├── src/cli/login/scriptable.rs
// ├── src/cli/login/scriptable/complete_device.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// ├── src/cli/login/vendor_flows.rs
// ├── src/cli/startup.rs
// └── src/cli/terminal/session_crash.rs
#![deny(unsafe_code)]
use jcode_logging as logging;
use jcode_storage as storage;
mod concurrency;
mod desktop;
pub use desktop::{record_desktop_active, record_desktop_update};
mod oauth_account;
pub use oauth_account::{
    OAUTH_ACCOUNT_NOTICE_TEXT, OAuthAccountNotice, acknowledge_oauth_account_notice_displayed,
    enqueue_oauth_account, pending_oauth_account_notice,
};
mod categories;
pub use categories::{TelemetryCategory, category_settings};
mod lifecycle;
pub use concurrency::{ConcurrencySession, begin_concurrency_session};
pub mod onboarding_trace;
mod state_support;
mod token_usage;
pub use token_usage::{ProviderUsage, record_token_usage, record_token_usage_for_provider};
mod usage_outbox;
use chrono::{DateTime, NaiveDate, Utc};
use jcode_usage_types::{
    AuthEvent, ErrorCounts, FeedbackEvent, InputTokenAccounting, InstallEvent, OnboardingStepEvent,
    SessionLifecycleEvent, SessionStartEvent, TelemetryProjectProfile as ProjectProfile,
    TelemetryToolCategory as ToolCategory, TelemetryWorkflowCounts, TodoSessionEvent, TurnEndEvent,
    UpgradeEvent, UsageReportEvent, classify_telemetry_tool_category as classify_tool_category,
    looks_like_telemetry_test_run as looks_like_test_run,
    mcp_telemetry_server_name as mcp_server_name, sanitize_feedback_text, sanitize_telemetry_label,
    telemetry_workflow_flags_from_counts,
};
pub use jcode_usage_types::{ErrorCategory, SessionEndReason};
use lifecycle::emit_lifecycle_event;
use serde_json::Value;
use state_support::*;
use std::collections::HashSet;
use std::sync::Mutex;
#[cfg(not(test))]
use std::sync::OnceLock;
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(test))]
use std::sync::mpsc::TrySendError;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

#[path = "lib_project_profile.rs"]
mod project_profile;
use project_profile::*;

mod session_outcome;
use session_outcome::*;

#[cfg(test)]
mod tests;

mod consent;
use consent::opt_out_marker_path;
pub use consent::{
    TelemetryOptOutSource, TelemetryStatus, content_sharing_enabled, is_enabled,
    opt_out_forced_by_env, opt_out_source, set_content_sharing_enabled, status,
};

mod preferences;
pub use preferences::{set_category_settings, set_usage_telemetry_enabled};

mod content;
pub use content::{record_feedback, record_transcript};

mod onboarding;
use onboarding::emit_onboarding_step_once;
#[cfg(test)]
use onboarding::should_record_install_for_id;
pub use onboarding::{
    record_auth_cancelled, record_auth_failed, record_auth_failed_reason, record_auth_started,
    record_auth_success, record_auth_surface_blocked, record_auth_surface_blocked_reason,
    record_install_if_first_run, record_provider_selected, record_setup_step_once,
    record_upgrade_if_needed,
};

// Cache successful starts only, so a transient failure can recover on the next send.
fn delivery_resource<T: Clone, E: std::fmt::Display>(
    slot: &Mutex<Option<T>>,
    name: &str,
    start: impl FnOnce() -> Result<T, E>,
) -> Option<T> {
    let Ok(mut slot) = slot.lock() else {
        logging::warn(&format!("telemetry {name} lock poisoned"));
        return None;
    };
    if slot.is_none() {
        match start() {
            Ok(value) => *slot = Some(value),
            Err(err) => logging::warn(&format!("failed to start telemetry {name}: {err}")),
        }
    }
    slot.clone()
}

mod http;
use http::*;

mod delivery;
pub use delivery::flush_pending;
use delivery::*;

mod events;
use events::*;

mod session;
#[cfg(test)]
use session::begin_session_with_mode;
pub use session::{
    begin_resumed_session, begin_session, begin_session_with_parent, current_provider_model,
    current_session_correlation_id, end_session, end_session_with_reason, record_crash,
    record_todo_update,
};

mod activity;
pub use activity::{
    record_assistant_response, record_connection_type, record_error, record_memory_injected,
    record_model_switch, record_provider_switch, record_tool_call, record_tool_failure,
    record_turn, record_user_cancelled,
};

mod tools;
#[cfg(test)]
use tools::increment_tool_category;
pub use tools::{TodoGateKind, record_command_family, record_todo_gate, record_tool_execution};

mod usage;
pub use usage::{
    UsageSource, record_provider_usage, record_provider_usage_with_model_attribution,
    record_response_usage, record_simple_completion_failure_usage, record_simple_completion_usage,
};

mod provenance;
use provenance::telemetry_envelope;
pub use provenance::{RuntimeProvenance, runtime_provenance};

mod private_file;

mod todo_state;
use todo_state::TodoSessionTelemetry;
pub use todo_state::{TelemetryScoreSummary, TodoTelemetryUpdate};

const BLOCKING_INSTALL_TIMEOUT: Duration = Duration::from_millis(1200);
const BLOCKING_LIFECYCLE_TIMEOUT: Duration = Duration::from_millis(800);
const BLOCKING_FIRST_PROMPT_TIMEOUT: Duration = Duration::from_millis(500);
const TELEMETRY_SCHEMA_VERSION: u32 = 6;

#[cfg(test)]
static TEST_EMITTED_PAYLOADS: Mutex<Vec<Value>> = Mutex::new(Vec::new());

// Error/switch counters live inside `SessionTelemetry` (guarded by
// `SESSION_STATE`) so increments, snapshots, and resets all happen under a
// single critical section and are naturally scoped to the owning session.
// Keeping them in a separate lock-free atomic domain previously let trailing
// `record_*` calls drift across session boundaries (see issue #394).
static SESSION_STATE: Mutex<Option<SessionTelemetry>> = Mutex::new(None);

#[derive(Debug, Clone)]
struct TurnTelemetry {
    turn_index: u32,
    started_at: Instant,
    last_activity_at: Instant,
    started_ms_since_session: u64,
    idle_before_turn_ms: Option<u64>,
    assistant_responses: u32,
    first_assistant_response_ms: Option<u64>,
    first_tool_call_ms: Option<u64>,
    first_tool_success_ms: Option<u64>,
    first_file_edit_ms: Option<u64>,
    first_test_pass_ms: Option<u64>,
    tool_calls: u32,
    tool_failures: u32,
    executed_tool_calls: u32,
    executed_tool_successes: u32,
    executed_tool_failures: u32,
    tool_latency_total_ms: u64,
    tool_latency_max_ms: u64,
    file_write_calls: u32,
    tests_run: u32,
    tests_passed: u32,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
    total_tokens: Option<u64>,
    feature_memory_used: bool,
    feature_swarm_used: bool,
    feature_web_used: bool,
    feature_email_used: bool,
    feature_mcp_used: bool,
    feature_side_panel_used: bool,
    feature_goal_used: bool,
    feature_selfdev_used: bool,
    feature_background_used: bool,
    feature_subagent_used: bool,
    feature_todo_used: bool,
    unique_mcp_servers: HashSet<String>,
    tool_cat_read_search: u32,
    tool_cat_write: u32,
    tool_cat_shell: u32,
    tool_cat_web: u32,
    tool_cat_memory: u32,
    tool_cat_subagent: u32,
    tool_cat_swarm: u32,
    tool_cat_email: u32,
    tool_cat_side_panel: u32,
    tool_cat_goal: u32,
    tool_cat_mcp: u32,
    tool_cat_other: u32,
    tool_cat_todo: u32,
    todo_gate_ownership_count: u32,
    todo_gate_feedback_loop_count: u32,
    todo_gate_alignment_count: u32,
    todo_gate_intent_count: u32,
    todo_gate_completion_count: u32,
    todo_gate_spike_count: u32,
}

#[derive(Debug, Clone)]
struct SessionTelemetry {
    session_id: String,
    correlation_id: String,
    started_at: Instant,
    started_at_utc: DateTime<Utc>,
    provider_start: String,
    model_start: String,
    parent_session_id: Option<String>,
    turns: u32,
    had_user_prompt: bool,
    had_assistant_response: bool,
    assistant_responses: u32,
    first_assistant_response_ms: Option<u64>,
    first_tool_call_ms: Option<u64>,
    first_tool_success_ms: Option<u64>,
    first_file_edit_ms: Option<u64>,
    first_test_pass_ms: Option<u64>,
    tool_calls: u32,
    tool_failures: u32,
    executed_tool_calls: u32,
    executed_tool_successes: u32,
    executed_tool_failures: u32,
    tool_latency_total_ms: u64,
    tool_latency_max_ms: u64,
    file_write_calls: u32,
    tests_run: u32,
    tests_passed: u32,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
    total_tokens: Option<u64>,
    feature_memory_used: bool,
    feature_swarm_used: bool,
    feature_web_used: bool,
    feature_email_used: bool,
    feature_mcp_used: bool,
    feature_side_panel_used: bool,
    feature_goal_used: bool,
    feature_selfdev_used: bool,
    feature_background_used: bool,
    feature_subagent_used: bool,
    feature_todo_used: bool,
    unique_mcp_servers: HashSet<String>,
    transport_https: u32,
    transport_persistent_ws_fresh: u32,
    transport_persistent_ws_reuse: u32,
    transport_cli_subprocess: u32,
    transport_native_http2: u32,
    transport_other: u32,
    agent_active_ms_total: u64,
    agent_model_ms_total: u64,
    agent_tool_ms_total: u64,
    session_idle_ms_total: u64,
    agent_blocked_ms_total: u64,
    time_to_first_agent_action_ms: Option<u64>,
    time_to_first_useful_action_ms: Option<u64>,
    spawned_agent_count: u32,
    background_task_count: u32,
    background_task_completed_count: u32,
    subagent_task_count: u32,
    subagent_success_count: u32,
    swarm_task_count: u32,
    swarm_success_count: u32,
    user_cancelled_count: u32,
    tool_cat_read_search: u32,
    tool_cat_write: u32,
    tool_cat_shell: u32,
    tool_cat_web: u32,
    tool_cat_memory: u32,
    tool_cat_subagent: u32,
    tool_cat_swarm: u32,
    tool_cat_email: u32,
    tool_cat_side_panel: u32,
    tool_cat_goal: u32,
    tool_cat_mcp: u32,
    tool_cat_other: u32,
    tool_cat_todo: u32,
    todo_gate_ownership_count: u32,
    todo_gate_feedback_loop_count: u32,
    todo_gate_alignment_count: u32,
    todo_gate_intent_count: u32,
    todo_gate_completion_count: u32,
    todo_gate_spike_count: u32,
    command_login_used: bool,
    command_model_used: bool,
    command_usage_used: bool,
    command_resume_used: bool,
    command_memory_used: bool,
    command_swarm_used: bool,
    command_goal_used: bool,
    command_selfdev_used: bool,
    command_feedback_used: bool,
    command_other_used: bool,
    previous_session_gap_secs: Option<u64>,
    sessions_started_24h: u32,
    sessions_started_7d: u32,
    active_sessions_at_start: u32,
    other_active_sessions_at_start: u32,
    max_concurrent_sessions: u32,
    current_turn: Option<TurnTelemetry>,
    resumed_session: bool,
    start_event_sent: bool,
    // Error/switch counters scoped to this session (see issue #394). Kept here
    // so all updates and reads stay under the SESSION_STATE lock.
    error_provider_timeout: u32,
    error_auth_failed: u32,
    error_tool_error: u32,
    error_mcp_error: u32,
    error_rate_limited: u32,
    provider_switches: u32,
    model_switches: u32,
    todo: TodoSessionTelemetry,
}

fn now_ms_since(started_at: Instant) -> u64 {
    started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

fn update_turn_activity_timestamp(turn: &mut TurnTelemetry, now: Instant) {
    if now >= turn.last_activity_at {
        turn.last_activity_at = now;
    }
}
