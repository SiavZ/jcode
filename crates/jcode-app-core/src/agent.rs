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
mod planning;
mod prompting;
mod provider;
mod response_recovery;
mod runtime_recovery;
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

impl Agent {
    pub(crate) fn restored_default_model(&self) -> Option<&str> {
        self.restored_default_model.as_deref()
    }

    pub fn user_choice_revision(&self) -> u64 {
        self.turn_ownership.observer().user_choice_revision()
    }

    pub(crate) fn server_turn_observer(&self) -> TurnObserver {
        self.turn_ownership.observer()
    }

    pub(crate) fn claim_runtime_mutation(&self) -> Result<RuntimeMutationLease> {
        self.turn_ownership.claim_mutation()
    }

    pub(crate) fn claim_server_turn(&self) -> Result<TurnLease> {
        self.turn_ownership.claim()
    }

    /// A signal that resolves once the current server turn releases its lease.
    /// Grab it under the agent lock, then await it without the lock held, so a
    /// just-cancelled resume can drop its lease before a replacement claims.
    pub(crate) fn turn_release_signal(&self) -> TurnReleaseSignal {
        self.turn_ownership.release_signal()
    }

    pub(crate) fn validate_server_turn(&self, lease: &TurnLease) -> Result<()> {
        self.turn_ownership.validate(lease)
    }

    /// The last streamed turn was a deliberate empty reply (`no_reply`).
    pub fn last_turn_no_reply(&self) -> bool {
        self.last_turn_no_reply
    }

    /// A turn dropped before it ran (a stale provider wake) did no work.
    pub fn end_turn_without_reply(&mut self) {
        self.last_turn_no_reply = true;
    }

    pub fn session_id(&self) -> &str {
        &self.session.id
    }

    /// Desktop self-development is selected by the session checkout, including
    /// restored sessions. It must not set the CLI canary/reload flags.
    pub fn is_desktop_selfdev(&self) -> bool {
        self.session
            .working_dir
            .as_deref()
            .map(std::path::Path::new)
            .and_then(jcode_selfdev_types::desktop_repo_root)
            .is_some()
    }

    pub(crate) fn set_working_dir_for_pending_context(&mut self, working_dir: Option<String>) {
        if working_dir.is_some() {
            if self.session.original_working_dir.is_none()
                && self.session.working_dir != working_dir
                && self
                    .session
                    .messages
                    .iter()
                    .any(|message| message.role == Role::User)
            {
                self.session.original_working_dir = self.session.working_dir.clone();
            }
            self.session.working_dir = working_dir;
            self.unlock_tools();
            self.session.refresh_initial_session_context_message();
        }
    }

    /// Get the last token usage from the most recent API request
    pub fn last_usage(&self) -> &TokenUsage {
        &self.last_usage
    }

    pub fn token_usage_totals(&self) -> crate::protocol::TokenUsageTotals {
        self.session.token_usage_totals()
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
