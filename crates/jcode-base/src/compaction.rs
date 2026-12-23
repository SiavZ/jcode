// Purpose: Track the active history boundary, provider budget and compaction mode for a conversation.
// Invariants: The caller owns message storage. A session cap can reduce the effective budget without replacing the model window.
// Outbound module/file tree:
// crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/active_char_estimate.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/image_history.rs
// ├── crates/jcode-base/src/compaction/recovery.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/compaction.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/session_commands/compaction.rs
// ├── crates/jcode-app-core/src/session_commands/compaction_outcome_tests.rs
// ├── crates/jcode-app-core/src/tool/batch_tests.rs
// ├── crates/jcode-app-core/src/tool/conversation_search.rs
// ├── crates/jcode-app-core/src/tool/conversation_search/tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/registry_output.rs
// ├── crates/jcode-app-core/src/tool/tests_part_03.rs
// ├── crates/jcode-app-core/src/tool/tests_part_04.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/persistence_tests.rs
// ├── crates/jcode-base/src/compaction/recovery.rs
// ├── crates/jcode-base/src/compaction/recovery_tests.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction_tests_additional_tests.rs
// ├── crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
//! Background compaction for conversation context management
//!
//! When context reaches 80% of the limit, kicks off background summarization.
//! User continues chatting while summary is generated. When ready, seamlessly
//! swaps in the compacted context.
//!
//! The CompactionManager does NOT store its own copy of messages. Instead,
//! callers pass `&[Message]` references when needed. The manager tracks how
//! many messages from the front have been compacted via `compacted_count`.
//!
//! ## Compaction Modes
//!
//! - **Reactive** (default): compact when context hits a fixed threshold (80%).
//! - **Proactive**: compact early based on predicted EWMA token growth rate.
//! - **Semantic**: compact based on embedding-detected topic shifts and
//!   relevance scoring. Falls back to proactive if embeddings are unavailable.

use crate::message::{ContentBlock, Message, Role};
use crate::provider::Provider;
use crate::provider::openai_request::{
    openai_encrypted_content_fallback_summary, openai_encrypted_content_is_sendable,
};
use anyhow::Result;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;
use tokio::task::JoinHandle;

pub use jcode_compaction_core::{
    CHARS_PER_TOKEN, COMPACTION_THRESHOLD, CRITICAL_THRESHOLD, CompactionAction, CompactionEvent,
    CompactionStats, DEFAULT_TOKEN_BUDGET, EMBED_MAX_CHARS_PER_MSG, EMBEDDING_HISTORY_WINDOW,
    EMERGENCY_IMAGE_MAX_CHARS, EMERGENCY_TOOL_RESULT_MAX_CHARS, LocalCompactionReason,
    MANUAL_COMPACT_MIN_THRESHOLD, MIN_TURNS_TO_KEEP, PAYLOAD_IMAGE_CHAR_BUDGET,
    RECENT_TURNS_TO_KEEP, SEMANTIC_EMBED_CACHE_CAPACITY, SUMMARY_PROMPT, SYSTEM_OVERHEAD_TOKENS,
    Summary, TOKEN_HISTORY_WINDOW, build_compaction_prompt, build_emergency_summary_text,
    checked_prompt_tokens, compacted_summary_text_block, content_char_count,
    effective_context_tokens_from_usage, emergency_strip_large_images,
    emergency_truncate_large_payloads, estimate_compaction_tokens, is_context_limit_error,
    is_image_rejection_error, is_request_payload_too_large_error, mean_embedding,
    message_char_count, reusable_cache_tokens_from_usage, safe_compaction_cutoff,
    semantic_cache_key, semantic_goal_text, semantic_message_text, strip_large_images_in_contents,
    summary_payload_char_count, uncached_input_tokens_from_usage,
};

mod accounting;
mod background;
mod recovery;
mod strategy;

pub use recovery::EmergencyRecovery;

const HARD_THRESHOLD_PENDING_WAIT_MS: u64 = 15_000;
const HARD_THRESHOLD_PENDING_POLL_MS: u64 = 50;

/// Result from background compaction task
struct CompactionResult {
    summary_text: String,
    openai_encrypted_content: Option<String>,
    duration_ms: u64,
    summarized_messages: usize,
}

struct CompactionOutcomeLog<'a> {
    trigger: &'a str,
    pre_tokens: u64,
    post_tokens: u64,
    messages_compacted: usize,
    messages_dropped: Option<usize>,
    duration_ms: u64,
    all_messages: &'a [Message],
}

struct HardThresholdWait {
    waited_ms: u64,
    applied: bool,
    timed_out: bool,
}

#[path = "compaction/active_char_estimate.rs"]
mod active_char_estimate;
use active_char_estimate::ActiveCharEstimate;
mod image_history;
pub use image_history::compact_request_images;

/// Manages background compaction of conversation context.
///
/// Does NOT own message data. The caller owns the messages and passes
/// references into methods that need them. After compaction, the manager
/// records `compacted_count` — the number of leading messages that have
/// been summarized and should be skipped when building API payloads.
pub struct CompactionManager {
    /// Number of leading messages that have been compacted into the summary.
    /// When building API messages, skip the first `compacted_count` messages.
    compacted_count: usize,

    /// Active summary (if we've compacted before)
    active_summary: Option<Summary>,

    /// Rolling char estimate for the active (non-compacted) message suffix.
    ///
    /// In the common append-only case this is maintained incrementally, so token
    /// estimation does not need to rescan the entire active history every time.
    /// Bundled with its own dirty flag so the value and staleness can never
    /// drift apart (see [`ActiveCharEstimate`]).
    active_chars: ActiveCharEstimate,

    /// Background compaction task handle
    pending_task: Option<JoinHandle<Result<CompactionResult>>>,

    /// User-facing trigger label for the currently running background compaction.
    pending_trigger: Option<String>,

    /// Turn index (relative to uncompacted messages) where pending compaction will cut off
    pending_cutoff: usize,

    /// Total turns seen (for tracking)
    total_turns: usize,

    /// When true, session restore/reseed has just loaded old history and
    /// compaction must stay disabled until a genuinely new message is added.
    suppress_compaction_until_new_message: bool,

    /// Token budget
    token_budget: usize,

    /// Model window before the operator cap, retained so removing/raising a cap
    /// can restore the budget without switching models.
    model_token_budget: usize,

    /// Per-session ceiling, replacing the global cap when set.
    context_cap_override: Option<usize>,

    /// Provider-reported input token usage from the latest request.
    /// Used to trigger compaction with real token counts instead of only heuristics.
    observed_input_tokens: Option<u64>,

    /// Learned `observed / char-estimate` ratio (f32 bits, 0 = unset).
    /// The chars/4 heuristic undercounts code, JSON and tool schemas, which made
    /// post-compaction reports claim ~69K while the next request was ~198K.
    /// Kept across compactions (observed tokens are reset there) so estimates
    /// stay honest until the provider reports again.
    estimate_calibration: std::sync::atomic::AtomicU32,

    /// Last compaction event (if any)
    last_compaction: Option<CompactionEvent>,

    // ── Mode & strategy ────────────────────────────────────────────────────
    /// Active compaction mode (set from config at construction)
    mode: crate::config::CompactionMode,

    /// Config snapshot for mode-specific parameters
    compaction_config: crate::config::CompactionConfig,

    /// Active provider name for resolving `[compaction.providers.<name>]` overrides
    active_provider: Option<String>,

    // ── Proactive mode state ───────────────────────────────────────────────
    /// Rolling window of observed token counts, one entry per turn snapshot.
    /// Used to compute EWMA growth rate for proactive compaction.
    token_history: VecDeque<u64>,

    /// Total turns elapsed since the last successful compaction.
    /// Used as a cooldown anti-signal.
    turns_since_last_compact: usize,

    // ── Semantic mode state ────────────────────────────────────────────────
    /// Per-turn embedding snapshots for topic-shift detection.
    /// Each entry is the L2-normalized embedding of the last assistant message
    /// of that turn (truncated to EMBED_MAX_CHARS_PER_MSG for speed).
    embedding_history: VecDeque<Vec<f32>>,

    /// Local cache for semantic compaction embeddings keyed by truncated-text hash.
    /// Stores both successful embeddings and failed lookups (`None`) so repeated
    /// semantic scans do not redo the same work.
    semantic_embed_cache: HashMap<u64, (Option<Vec<f32>>, u64)>,

    /// Monotonic recency counter for the semantic embedding cache LRU.
    semantic_embed_cache_counter: u64,
}

impl CompactionManager {
    pub fn new() -> Self {
        let cfg = crate::config::config().compaction.clone();
        let mode = cfg.mode.clone();
        Self {
            compacted_count: 0,
            active_summary: None,
            active_chars: ActiveCharEstimate::default(),
            pending_task: None,
            pending_trigger: None,
            pending_cutoff: 0,
            total_turns: 0,
            suppress_compaction_until_new_message: false,
            token_budget: Self::capped_budget(&cfg, DEFAULT_TOKEN_BUDGET),
            model_token_budget: DEFAULT_TOKEN_BUDGET,
            context_cap_override: None,
            observed_input_tokens: None,
            estimate_calibration: std::sync::atomic::AtomicU32::new(0),
            last_compaction: None,
            mode,
            compaction_config: cfg,
            active_provider: None,
            token_history: VecDeque::with_capacity(TOKEN_HISTORY_WINDOW + 1),
            turns_since_last_compact: 0,
            embedding_history: VecDeque::with_capacity(EMBEDDING_HISTORY_WINDOW + 1),
            semantic_embed_cache: HashMap::with_capacity(SEMANTIC_EMBED_CACHE_CAPACITY),
            semantic_embed_cache_counter: 0,
        }
    }

    /// Reset all compaction state
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn with_budget(mut self, budget: usize) -> Self {
        self.set_budget(budget);
        self
    }

    /// Update the token budget (e.g., when model changes)
    pub fn set_budget(&mut self, budget: usize) {
        self.model_token_budget = budget;
        self.refresh_context_cap();
    }

    /// Update the active provider name used to resolve `[compaction.providers.<name>]` overrides.
    pub fn set_provider(&mut self, provider: &str) {
        let trimmed = provider.trim();
        let next = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        if self.active_provider != next {
            self.active_provider = next;
        }
        self.refresh_context_cap();
    }

    /// Convenience helper to update both token budget and active provider together.
    pub fn set_budget_for_provider(&mut self, budget: usize, provider: &str) {
        let trimmed = provider.trim();
        self.active_provider = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        self.model_token_budget = budget;
        self.refresh_context_cap();
    }

    pub fn active_provider(&self) -> Option<&str> {
        self.active_provider.as_deref()
    }

    /// Set the per-session context ceiling. `None` or zero restores the global cap.
    pub fn set_context_cap_override(&mut self, cap: Option<usize>) {
        self.context_cap_override = cap.filter(|cap| *cap > 0);
        self.refresh_context_cap();
    }

    /// Return the session override, not the effective model-limited budget.
    pub fn context_cap_override(&self) -> Option<usize> {
        self.context_cap_override
    }

    fn refresh_context_cap(&mut self) {
        let live_cfg = &crate::config::config().compaction;
        self.compaction_config.max_context_tokens = live_cfg.max_context_tokens;
        self.compaction_config.providers = live_cfg.providers.clone();
        let cap = self.context_cap_override.unwrap_or_else(|| {
            self.compaction_config
                .effective_max_context_tokens(self.active_provider.as_deref())
        });
        self.token_budget = if cap > 0 {
            self.model_token_budget.min(cap)
        } else {
            self.model_token_budget
        };
    }

    /// Apply `[compaction] max_context_tokens` so a large-window model cannot
    /// push per-turn context past the operator's chosen ceiling.
    fn capped_budget(cfg: &crate::config::CompactionConfig, budget: usize) -> usize {
        if cfg.max_context_tokens > 0 {
            budget.min(cfg.max_context_tokens)
        } else {
            budget
        }
    }

    fn effective_reactive_threshold(&self) -> f32 {
        self.compaction_config
            .effective_reactive_threshold(self.active_provider.as_deref())
    }

    fn effective_reactive_threshold_tokens(&self) -> usize {
        self.compaction_config
            .effective_reactive_threshold_tokens(self.active_provider.as_deref())
    }

    fn effective_proactive_floor(&self) -> f32 {
        self.compaction_config
            .effective_proactive_floor(self.active_provider.as_deref())
    }

    fn effective_proactive_floor_tokens(&self) -> usize {
        self.compaction_config
            .effective_proactive_floor_tokens(self.active_provider.as_deref())
    }

    /// Get current token budget
    pub fn token_budget(&self) -> usize {
        self.token_budget
    }

    /// Get the active (uncompacted) messages from a full message list.
    /// Skips the first `compacted_count` messages.
    fn active_messages<'a>(&self, all_messages: &'a [Message]) -> &'a [Message] {
        // If session restore/replay leaves the manager with bookkeeping from a
        // longer message vector, never fall back to the full transcript. That
        // makes already-compacted messages active again and can drive repeated
        // emergency compaction loops. Clamp to the end instead: all available
        // messages are covered by the summary until new turns arrive.
        let start = self.compacted_count.min(all_messages.len());
        &all_messages[start..]
    }

    /// Check if compaction is in progress
    pub fn is_compacting(&self) -> bool {
        self.pending_task.is_some()
    }

    /// Get the active compaction mode
    pub fn mode(&self) -> crate::config::CompactionMode {
        self.mode.clone()
    }

    /// Change the active compaction mode for this session at runtime.
    pub fn set_mode(&mut self, mode: crate::config::CompactionMode) {
        self.mode = mode.clone();
        self.compaction_config.mode = mode;
    }

    fn mode_trigger_label(&self) -> &'static str {
        self.mode.as_str()
    }

    /// Get the number of compacted (summarized) messages
    pub fn compacted_count(&self) -> usize {
        self.compacted_count
    }

    /// Get the character count of the active summary (0 if none)
    pub fn summary_chars(&self) -> usize {
        self.active_summary
            .as_ref()
            .map(summary_payload_char_count)
            .unwrap_or(0)
    }

    /// Get the current number of active, un-compacted messages.
    pub fn active_messages_count(&self) -> usize {
        self.total_turns.saturating_sub(self.compacted_count)
    }
}

impl Default for CompactionManager {
    fn default() -> Self {
        Self::new()
    }
}

#[path = "compaction/summary_generation.rs"]
mod summary_generation;
use summary_generation::generate_compaction_artifact;
#[cfg(test)]
use summary_generation::validate_compaction_summary;

#[path = "compaction_transfer.rs"]
mod transfer;
pub use transfer::build_transfer_compaction_state;

#[cfg(test)]
#[path = "compaction_tests.rs"]
mod tests;
