// Purpose: Hold the session, provider and tool state shared across agent turn implementations.
// Invariants: Keep turn ownership, concurrency tracking and tool policy registration attached to each agent instance.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent/cache_monitor.rs
// ├── crates/jcode-app-core/src/agent/cache_monitor_tests.rs
// ├── crates/jcode-app-core/src/agent/cache_request.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/environment.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/idle_hibernation.rs
// ├── crates/jcode-app-core/src/agent/inline_tail.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/model_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/open_work.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/runtime_recovery.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/startup_accounts.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/stream_lifecycle.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent/utils.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent.rs
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor.rs, cache_monitor_tests.rs, compaction.rs}
// ├── ./crates/jcode-app-core/src/agent/{compaction_context_limit_tests.rs, construction.rs, conversation_reset.rs}
// ├── ./crates/jcode-app-core/src/agent/{environment.rs, history_state.rs, idle_hibernation.rs, interrupts.rs, lifecycle.rs}
// ├── ./crates/jcode-app-core/src/agent/{messages.rs, metadata_commands.rs, model_usage_tests.rs, planning.rs, prompting.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting_profile_tests.rs, prompting_recovery_tests.rs, provider.rs}
// ├── ./crates/jcode-app-core/src/agent/{provider_metadata_tests.rs, provider_prewarm.rs, response_recovery.rs}
// ├── ./crates/jcode-app-core/src/agent/{retry_rollback_usage_tests.rs, runtime_recovery.rs, serverless_route_safety_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{session_access.rs, session_lease_check.rs, session_memory_extraction.rs}
// ├── ./crates/jcode-app-core/src/agent/{session_restore.rs, startup_accounts.rs, status.rs, stream_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/agent/{stream_request_preparation.rs, streaming.rs, swarm_reminder_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{tool_handoff.rs, tool_history.rs, tool_unlock.rs, turn_announcements.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_execution.rs, turn_history.rs, turn_loop_policy.rs, turn_loops.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_loops_tests.rs, turn_network_recovery_blocking.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_network_recovery_mpsc.rs, turn_streaming_mpsc.rs}
// ├── ./crates/jcode-app-core/src/agent/{turn_streaming_mpsc_helpers.rs, turn_streaming_mpsc_tests.rs, turn_usage.rs}
// ├── ./crates/jcode-app-core/src/agent/compaction/{recovery.rs} ./crates/jcode-app-core/src/agent/messages/{attempt_usage.rs}
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs} ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs} ./crates/jcode-app-core/src/{agent_tests.rs}
// ├── ./crates/jcode-app-core/src/{agent_tests_additional_tests.rs, agent_tests_credential_route_tests.rs, lib.rs}
// ├── ./crates/jcode-app-core/src/{overnight.rs, server.rs, serverless_runtime.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs, cache_session_affinity.rs, checkpoint_input.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{compile_remote.rs, concurrency.rs, concurrency_construction.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{deferred_tools.rs, desktop_selfdev.rs, mcp_remote_cache.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{native_agent_route.rs, network_disconnect_recovery.rs, rewind.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{sdk_prompt_tests.rs, session_accounts.rs, soft_interrupt_images.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{system_prompt_reminder.rs, tool_streaming.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/native_agent_route/{serverless_relay.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/{replay_guard.rs, usage_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{usage.rs} ./crates/jcode-app-core/src/ambient/{runner_cycle.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_delivery.rs} ./crates/jcode-app-core/src/server/{account_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_choice.rs, account_startup_cli_tests.rs, account_startup_control.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, account_switch.rs, account_usage.rs}
// ├── ./crates/jcode-app-core/src/server/{available_models_cache.rs, available_models_cache_tests.rs, background_wake.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions.rs, client_actions_metadata_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_01_tests.rs, client_actions_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_part_03_tests.rs, client_actions_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_actions_resume_tests.rs, client_checkpoint.rs, client_comm_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_compaction.rs, client_disconnect_cleanup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_event_control.rs, client_input_shell.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle.rs, client_lifecycle_catalog_retry_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_01_tests.rs, client_lifecycle_part_02_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_03_tests.rs, client_lifecycle_part_04_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_05_tests.rs, client_lifecycle_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_memory_extraction.rs, client_processing.rs}
// ├── ./crates/jcode-app-core/src/server/{client_response_capability.rs, client_response_capability_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_resume_all.rs, client_runtime_types.rs, client_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_session_mcp.rs, client_session_tests.rs, client_settings.rs, client_state.rs}
// ├── ./crates/jcode-app-core/src/server/{client_state_tests.rs, client_subscribe_context.rs, client_target_attach_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_transfer.rs, client_turn_controls.rs, client_turn_execution.rs}
// ├── ./crates/jcode-app-core/src/server/{client_turn_runner.rs, comm_control.rs, comm_control_assigned.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_control_tests.rs, comm_session_agent_def_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_policy_tests.rs, comm_session_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync_summary_tests.rs, cycle_model.rs, debug_command_exec.rs, debug_jobs.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_model_choice.rs, debug_server_memory_efficiency_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_server_state.rs, debug_swarm_read.rs, gateway_consent_tests.rs, headless.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_live_turn_tests.rs, headless_recovery.rs, history_paging.rs}
// ├── ./crates/jcode-app-core/src/server/{idle_hibernation.rs, live_context_tests.rs, live_turn.rs, mobile_local_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{model_refresh.rs, premium_mode_control.rs, provider_control.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_busy_tests.rs, provider_control_model_events.rs}
// ├── ./crates/jcode-app-core/src/server/{provider_control_replacement.rs, queue_tests.rs, reload_snapshots.rs}
// ├── ./crates/jcode-app-core/src/server/{request_watchdog.rs, runtime_commands.rs, runtime_mcp.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_memory_sampling.rs, runtime_special_commands.rs, runtime_ssh_accounts.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_host.rs, runtime_ssh_loops.rs, runtime_ssh_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_sessions.rs, runtime_upgrade.rs, runtime_upgrade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_manager.rs, session_manager_tests.rs, session_metadata.rs, state.rs}
// ├── ./crates/jcode-app-core/src/server/{subscription_mcp_rebind.rs, subscription_readiness.rs, tests.rs, turn_failover.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_failover_helpers_01.rs, turn_failover_instance_tests.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_race_tests.rs, usage_limit_resume_restore_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_tests.rs, worker_revive.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{control_requests.rs, reattach.rs, sdk_callbacks.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{stream_coalescing.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, reload_request.rs, restore.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, readiness.rs, working_dir.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{session_mcp.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{catalog.rs, history.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
// ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_double.rs, cancellation.rs, overload.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{resume_bookkeeping.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{model_updates.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{commands.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_swarm_read/{queries.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{debug_execution_tests.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer_tests/{admission.rs}
// ├── ./crates/jcode-app-core/src/server/headless_durable_recovery_tests/{resume_and_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/jade_relay/{delivery.rs}
// ├── ./crates/jcode-app-core/src/server/live_turn/{durable_error_tests.rs, eligibility.rs, execution.rs, wake.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{deferred_operations.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, auth_selection.rs, model_catalog.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_commands/{dispatch.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_accounts/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops/{commands.rs, followups.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs, turn_end.rs, worker_lanes.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{workflow.rs}
// ├── ./crates/jcode-app-core/src/server/state/{interrupts.rs}
// ├── ./crates/jcode-app-core/src/server/state_turn_delivery_tests/{channel.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{inline.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_completion_tests/{resume.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{retry.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/tests/{claude_code.rs, message_turns.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{driver.rs, turn.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{cancellation.rs, inference_routing_tests.rs, interleaves.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation.rs, hosted_search_tests.rs, swarm_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{turn_handoff.rs}
// ├── ./crates/jcode-app-core/src/tool/{creation_policy_tests.rs, skill_generation_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/tests/{mcp_collision.rs, sdk.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/{serverless_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/serverless_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs} ./src/cli/auth_test/{tool_smoke.rs}
// ├── ./src/cli/{commands.rs, commands_json_output.rs} ./src/cli/commands/{json_output_usage_tests.rs, run_agent.rs}
// ├── ./src/cli/commands/{run_ndjson.rs} ./src/cli/commands/tests/{background_completions.rs, one_shot_sessions.rs}
// └── ./src/cli/commands/tests/{session_routing.rs} ./src/cli/dispatch/{command_dispatch.rs}
#![cfg_attr(test, allow(clippy::await_holding_lock))]
#[cfg(test)]
mod cache_monitor_tests;
mod compaction;
mod construction;
mod conversation_reset;
mod environment;
mod history_state;
mod idle_hibernation;
mod inline_tail;
mod interrupts;
mod lifecycle;
mod messages;
#[cfg(test)]
mod model_usage_tests;
mod open_work;
mod planning;
mod prompting;
mod provider;
mod response_recovery;
mod runtime_recovery;
mod session_access;
mod startup_accounts;
mod status;
mod streaming;
#[cfg(test)]
mod swarm_reminder_tests;
mod tool_history;
mod tools;
mod turn_execution;
mod turn_loops;
mod turn_ownership;
pub(crate) use turn_ownership::{
    RuntimeMutationLease, TurnLease, TurnObserver, TurnPublicationPin, TurnReleaseSignal,
};
mod turn_streaming_mpsc;
pub use tools::tool_error_result;
pub use turn_streaming_mpsc::{JCODE_NATIVE_TOOLS, take_relayed_round};
mod utils;

use self::streaming::{send_stream_keepalive_mpsc, stream_keepalive_ticker};
use self::tools::{
    cap_sdk_tool_content_for_history, cap_tool_output_for_history, print_tool_summary,
    tool_output_side_pane_images, tool_output_to_content_blocks,
};
use self::utils::trace_enabled;
use crate::build;
use crate::bus::{Bus, BusEvent, SubagentStatus, ToolEvent, ToolStatus};
use crate::cache_tracker::CacheTracker;
use crate::compaction::CompactionEvent;
use crate::id;
use crate::logging;
use crate::message::{
    ContentBlock, Message, Role, StreamEvent, TOOL_OUTPUT_MISSING_TEXT, ToolCall, ToolDefinition,
};
use crate::protocol::{HistoryMessage, ServerEvent};
use crate::provider::{NativeToolResult, Provider, ProviderRuntimeState};
use crate::session::{GitState, Session, SessionStatus, StoredDisplayRole, StoredMessage};
use crate::skill::SkillRegistry;
use crate::tool::{Registry, ToolContext, ToolExecutionMode};
use anyhow::Result;
use futures::StreamExt;
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use interrupts::{NoToolCallOutcome, PostToolInterruptOutcome};
pub use jcode_agent_runtime::{
    BackgroundToolSignal, GracefulShutdownSignal, InterruptSignal, SoftInterruptMessage,
    SoftInterruptQueue, SoftInterruptSource, StreamError,
};

static JCODE_REPO_SOURCE_STATE: LazyLock<(Option<String>, Option<bool>)> = LazyLock::new(|| {
    crate::build::get_repo_dir()
        .map(|repo_dir| {
            (
                build::current_git_hash(&repo_dir).ok(),
                build::is_working_tree_dirty(&repo_dir).ok(),
            )
        })
        .unwrap_or((None, None))
});
static WORKING_GIT_STATE_CACHE: LazyLock<StdMutex<HashMap<PathBuf, Option<GitState>>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));
const STREAM_KEEPALIVE_PONG_ID: u64 = 0;

#[path = "agent/cache_request.rs"]
mod cache_request;
use cache_request::kv_cache_request_event;

#[path = "agent/cache_monitor.rs"]
mod cache_monitor;

#[path = "agent/stream_lifecycle.rs"]
mod stream_lifecycle;
use stream_lifecycle::log_agent_provider_stream_lifecycle;

/// Token usage from the last API request
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<crate::protocol::UsagePricingStatus>,
}

#[derive(Debug, Clone)]
struct RewindUndoSnapshot {
    messages: Vec<StoredMessage>,
    visible_message_count: usize,
}

pub struct Agent {
    turn_ownership: turn_ownership::TurnOwnership,
    restored_default_model: Option<String>,
    provider: Arc<dyn Provider>,
    registry: Registry,
    skills: Arc<SkillRegistry>,
    session: Session,
    execution_lock: Option<Arc<std::fs::File>>,
    auto_poke_guard: crate::todo::AutoPokeGuard,
    active_skill: Option<String>,
    allowed_tools: Option<HashSet<String>>,
    disabled_tools: HashSet<String>,
    /// Generation-scoped ownership of this Agent's global tool-policy entry.
    _tool_policy_registration: crate::tool::SessionToolPolicyRegistration,
    /// MCP top-level definition exposure policy captured when the session starts.
    mcp_tools_mode: crate::config::McpToolsMode,
    /// Provider-specific session ID for conversation resume (e.g., Claude Code CLI session)
    provider_session_id: Option<String>,
    /// A failed rewind reset must be retried before any provider completion.
    provider_conversation_reset_pending: bool,
    /// Instruction-only changes retire upstream prompt snapshots without
    /// discarding the active compacted conversation. History rewinds win.
    preserve_compaction_on_provider_reset: bool,
    /// Last upstream provider (OpenRouter) observed for this session
    last_upstream_provider: Option<String>,
    /// Last observed transport/connection type for this session
    last_connection_type: Option<String>,
    /// Last provider-supplied human-readable transport detail for this session
    last_status_detail: Option<String>,
    /// Per-provider account pin the provider reported after the last pin
    /// change or post-stream sync. Only a change from this baseline is a move
    /// made by the provider itself (failover).
    observed_account_pins: std::collections::BTreeMap<
        crate::provider::AccountProviderKind,
        Option<crate::provider::AccountPin>,
    >,
    /// Account pins restore dropped, with the reason to show the user.
    pending_account_notices: Vec<(crate::provider::AccountProviderKind, String)>,
    /// Caller id of the queued message the next saved user input delivers.
    pub(crate) turn_delivery: Option<String>,
    /// Native control rows supplied by this call, never recovered as user input.
    claude_transient: Vec<String>,
    pub(crate) input_owner: String,
    deliveries: interrupts::DeliveryState,
    /// Pending swarm alerts to inject into the next turn
    pending_alerts: Vec<String>,
    /// Tool call ids observed in the current session transcript.
    tool_call_ids: HashSet<String>,
    /// Tool result ids observed in the current session transcript.
    tool_result_ids: HashSet<String>,
    /// Number of stored session messages already indexed for missing tool-output repair.
    tool_output_scan_index: usize,
    /// Soft interrupt queue: messages to inject at next safe point without cancelling
    /// Uses std::sync::Mutex so it can be accessed without async, even while agent is processing
    soft_interrupt_queue: SoftInterruptQueue,
    /// Signal from client to move the currently executing tool to background
    background_tool_signal: InterruptSignal,
    /// Signal to gracefully stop generation (checkpoint partial response and exit)
    graceful_shutdown: InterruptSignal,
    /// Client-side cache tracking for detecting append-only violations
    cache_tracker: CacheTracker,
    /// Classifies provider-reported KV cache misses for every client.
    kv_cache_monitor: crate::kv_cache_monitor::KvCacheMonitor,
    /// Last token usage from API request (for debug socket queries)
    last_usage: TokenUsage,
    /// Locked tool list: once the first API request is sent, freeze the tool list
    /// to avoid cache invalidation when MCP tools arrive asynchronously.
    /// Cleared on compaction/reset.
    locked_tools: Option<Vec<ToolDefinition>>,
    /// One-shot guard for the async MCP-registration race (#206).
    ///
    /// MCP servers connect on a background task and register `mcp__*` tools
    /// seconds after the session starts (we deliberately do NOT block the first
    /// turn on MCP connection, so the user can talk to the agent immediately).
    /// The first turn therefore locks a snapshot without MCP tools. We allow
    /// exactly one rebuild to pick them up — an intentional, one-time provider
    /// prompt-cache miss. Once that rebuild happens (or we confirm there are no
    /// MCP tools to wait for), this is set so the per-turn registry scan stops.
    /// Reset whenever the tool list is intentionally unlocked.
    mcp_late_register_resolved: bool,
    /// Before/after token counts from the last context-limit auto-recovery,
    /// consumed when the turn loop announces the compaction to clients.
    last_recovery_compaction: Option<(u64, u64, usize)>,
    /// The last streamed turn ended with `NO_REPLY_STOP_REASON`: it did no
    /// work, so turn-end follow-ups such as auto-poke must not count it.
    last_turn_no_reply: bool,
    /// Whether `locked_tools` was built for provider-native deferred MCP
    /// loading. A mid-session model/provider switch can change that
    /// capability; the snapshot must then be rebuilt, or the new provider
    /// would get a surface built for the other path (for example
    /// `mcp_search` without `mcp_call` or any MCP tools).
    locked_tools_native_deferred: bool,
    /// MCP tools already described to the model, either in the locked tool
    /// snapshot or by a late-tool transcript announcement.
    announced_mcp_tools: HashSet<String>,
    /// Transcript index already scanned for MCP tools described there.
    announced_mcp_scan_index: usize,
    /// `server:status` problems (failed, needs approval) already told to the model.
    announced_mcp_problems: HashSet<String>,
    /// When MCP server problems were last checked; the check is throttled.
    mcp_problems_checked_at: Option<Instant>,
    /// AGENTS.md is session bootstrap input. Keep the captured text stable so
    /// tool writes do not mutate the provider's cacheable prefix mid-session.
    agents_md_snapshot: (Option<String>, crate::prompt::ContextInfo),
    /// The "Available Skills" system-prompt section is session bootstrap input
    /// too. Installing a skill mid-session must not rewrite the cached system
    /// prefix (that forces a KV cache miss on everything after it), so the
    /// list is frozen here and later installs are announced in the transcript.
    prompt_skills_snapshot: Vec<crate::prompt::SkillInfo>,
    /// Skill names already described to the model, either in the frozen
    /// system-prompt list or by a late-skill transcript announcement.
    announced_skills: HashSet<String>,
    /// Transcript index already scanned for late-skill announcements.
    announced_skills_scan_index: usize,
    /// Whether memory features are enabled for this session
    memory_enabled: bool,
    /// One-step undo snapshot captured before the most recent rewind.
    rewind_undo_snapshot: Option<RewindUndoSnapshot>,
    /// Channel for tools to request stdin input from the user
    stdin_request_tx: Option<tokio::sync::mpsc::UnboundedSender<crate::tool::ClientInputRequest>>,
    /// Whether `ask_user` is registered for an attached client that renders it.
    ask_user_enabled: bool,
    /// Canonical reducer-backed view of runtime provider/model selection.
    provider_runtime_state: ProviderRuntimeState,
    /// When true, this session is an inline swarm worker: stream a throttled
    /// output tail to the global bus so the coordinator's inline gallery can
    /// render a live viewport. Off for normal sessions to avoid bus traffic.
    inline_output_tap: bool,
    /// Rolling activity tail (text + tool markers) for the inline output tap.
    /// Persists across turns so the coordinator's viewport never blanks at
    /// turn boundaries or freezes during long tool calls.
    inline_tail: inline_tail::InlineTailBuffer,
    /// Prevent duplicate content uploads when shutdown/finalization is invoked
    /// more than once for the same in-memory agent.
    transcript_telemetry_sent: bool,
    /// A provisional Agent defers the process-level telemetry session until it
    /// commits. Reload reconnects replace it with the resumed session first, so
    /// it never begins or ends one (that was a phantom zero-turn session plus
    /// sync file I/O on every reconnect's accept path).
    telemetry_session_deferred: bool,
    /// Whether reasoning effort was explicitly chosen by the user or restored from a saved session.
    reasoning_effort_user_override: bool,
    /// Whether the Jarvis default reasoning effort (`none`) has already been applied to this session.
    jarvis_default_effort_applied: bool,
    /// Per-turn gateway policy. Never stored in the conversation or given to children.
    pub(crate) hosted_jarvis: Option<jcode_serverless::gateway::JarvisMode>,
    /// One logical runtime session, independent of the process-global legacy
    /// telemetry slot and of any TUI clients viewing this agent.
    concurrency_session: Option<crate::telemetry::ConcurrencySession>,
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
