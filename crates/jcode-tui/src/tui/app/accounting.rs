// Purpose: Hold token totals, reusable prefix signatures, cache miss samples and live streaming progress.
// Invariants: Invalidate the memoized text hash before mutation and retain distinct turn and session counters.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/response_output.rs
// └── crates/jcode-tui/src/tui/ui.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/cache_miss.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_details.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_attribution.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app_cache_prefix.rs
// └── crates/jcode-tui/src/tui/app_kv_cache_summary.rs
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui::app) struct KvCacheRequestSignature {
    pub(in crate::tui::app) system_static_hash: u64,
    pub(in crate::tui::app) tools_hash: u64,
    pub(in crate::tui::app) messages_hash: u64,
    pub(in crate::tui::app) message_hashes: Vec<u64>,
    pub(in crate::tui::app) message_count: usize,
    pub(in crate::tui::app) tool_count: usize,
    pub(in crate::tui::app) system_static_chars: usize,
    pub(in crate::tui::app) tools_json_chars: usize,
    pub(in crate::tui::app) messages_json_chars: usize,
    pub(in crate::tui::app) ephemeral_hash: Option<u64>,
    pub(in crate::tui::app) ephemeral_chars: usize,
    pub(in crate::tui::app) ephemeral_message_count: usize,
}

#[derive(Debug, Clone)]
pub(super) struct KvCacheBaseline {
    /// Session this baseline was captured for. Baselines must only be diffed
    /// against requests from the same session; otherwise a session switch makes
    /// the new (often smaller) history look like a broken prefix and produces a
    /// spurious `harness:_prefix_changed` miss.
    pub(super) session_id: Option<String>,
    /// Cache-history generation this baseline belongs to. Compaction replaces
    /// the provider-facing transcript, so a baseline captured before it must
    /// never be compared with or restored over the compacted request history.
    pub(super) cache_generation: u64,
    /// Effective prompt size of the last completed request. This includes input,
    /// cache-read, and cache-creation tokens for split-accounting providers like
    /// Anthropic. It is the reusable cached prefix, meaning what gets resent if
    /// the cache goes cold, not the bare `input` field, which for split providers
    /// is only the uncached remainder of that one request.
    pub(super) input_tokens: u64,
    pub(super) completed_at: Instant,
    /// UTC day the baseline request was sent. Anthropic drops conversation
    /// caches at 00:00 UTC, so a straddling miss is attributed, not alarmed.
    pub(super) utc_day: i64,
    /// Retention selected when the request started, not the current preference.
    pub(super) cache_ttl_secs: Option<u64>,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) upstream_provider: Option<String>,
    /// OAuth account that served the request (caches are per account).
    pub(super) account: Option<String>,
    pub(super) signature: Option<KvCacheRequestSignature>,
}

#[derive(Debug, Clone)]
pub(super) struct PendingKvCacheRequest {
    /// None when usage arrived without a matching request-start event.
    pub(super) started_at: Option<Instant>,
    /// UTC day the request was sent.
    pub(super) utc_day: i64,
    pub(super) cache_ttl_secs: Option<u64>,
    pub(super) turn_number: usize,
    pub(super) call_index: u16,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) upstream_provider: Option<String>,
    pub(super) account: Option<String>,
    pub(super) signature: Option<KvCacheRequestSignature>,
    pub(super) baseline_messages_prefix_matches: Option<bool>,
    pub(super) baseline: Option<KvCacheBaseline>,
    pub(super) cache_generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KvCacheMissReason {
    Compaction,
    ProviderSwitch,
    AccountSwitch,
    ModelSwitch,
    UpstreamSwitch,
    Expired,
    DailyRollover,
    HarnessSystemChanged,
    HarnessToolsChanged,
    HarnessPrefixChanged,
    ZeroRead,
    LowRead,
    Unknown,
}

impl KvCacheMissReason {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Compaction => "compaction refresh",
            Self::ProviderSwitch => "provider switch",
            Self::AccountSwitch => "account switch",
            Self::ModelSwitch => "model switch",
            Self::UpstreamSwitch => "upstream switch",
            Self::Expired => "expired",
            Self::DailyRollover => "daily rollover",
            Self::HarnessSystemChanged => "harness: system changed",
            Self::HarnessToolsChanged => "harness: tools changed",
            Self::HarnessPrefixChanged => "harness: prefix changed",
            Self::ZeroRead => "zero read",
            Self::LowRead => "low read",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct KvCacheMissSample {
    pub(super) turn_number: usize,
    pub(super) call_index: u16,
    pub(super) missed_tokens: u64,
    pub(super) reason: KvCacheMissReason,
}

/// Session-wide token and cache accounting accumulated across all turns.
///
/// Grouped out of [`App`] to keep the cohesive token/cache totals together. The
/// `total_*` fields accumulate over the whole session; the `last_*` fields hold
/// the most recently reported per-turn values used for cache TTL display.
#[derive(Clone, Debug, Default)]
pub(super) struct TokenAccounting {
    // Total session token usage (accumulated across all turns)
    pub(super) total_input_tokens: u64,
    pub(super) total_output_tokens: u64,
    // Total session KV cache usage for turns where the provider reported cache telemetry.
    pub(super) total_cache_reported_input_tokens: u64,
    pub(super) total_cache_prompt_tokens: u64,
    pub(super) total_cache_read_tokens: u64,
    pub(super) total_cache_creation_tokens: u64,
    pub(super) total_cache_optimal_input_tokens: u64,
    /// Cache reads only from requests that also contributed an optimal denominator.
    pub(super) total_cache_optimal_read_tokens: u64,
    pub(super) last_cache_reported_input_tokens: Option<u64>,
    pub(super) last_cache_prompt_tokens: Option<u64>,
    pub(super) last_cache_read_tokens: Option<u64>,
    pub(super) last_cache_creation_tokens: Option<u64>,
    pub(super) last_cache_optimal_input_tokens: Option<u64>,
    pub(super) cache_next_optimal_input_tokens: Option<u64>,
    /// Whether the most recently recorded request contributed an optimal
    /// denominator, so later usage snapshots for that same request keep
    /// `total_cache_optimal_read_tokens` in step with the read total.
    pub(super) current_request_has_optimal: bool,
}

/// KV cache baseline tracking and per-turn cache-miss attribution.
///
/// Grouped out of [`App`]. The baseline and pending-request fields drive cache
/// telemetry recording; the turn/call indices and miss samples feed the cache
/// hit/miss attribution surfaced in the info widget.
#[derive(Clone, Debug, Default)]
pub(super) struct KvCacheState {
    pub(super) kv_cache_baseline: Option<KvCacheBaseline>,
    pub(super) pending_kv_cache_request: Option<PendingKvCacheRequest>,
    /// Incremented whenever compaction replaces the provider-facing history.
    /// Pending requests retain the generation they started in so an older
    /// in-flight request cannot restore a stale baseline after compaction.
    pub(super) cache_generation: u64,
    pub(super) current_api_usage_recorded: bool,
    pub(super) kv_cache_turn_number: Option<usize>,
    pub(super) kv_cache_turn_call_index: u16,
    pub(super) kv_cache_miss_samples: Vec<KvCacheMissSample>,
    /// Learned normal tail gap for implicit-cache providers.
    pub(super) kv_cache_tail: crate::kv_cache_monitor::TailGapModel,
    /// Baseline completion time the cold-cache warning was last pushed for.
    ///
    /// The warning fires at most once per cache write: the idle tick warns as
    /// soon as the TTL expires, and the request-start fallback is suppressed
    /// for the same cold period. A newly completed call refreshes the
    /// baseline's `completed_at`, which re-arms the warning automatically.
    pub(super) cold_cache_warned_baseline_completed_at: Option<Instant>,
}

/// Where a cold-cache warning is being surfaced from, so the copy can say
/// "will be resent with your next message" while idle vs "may be resent on
/// this request" when the request is already being built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColdCacheWarningTrigger {
    /// The prompt-cache TTL expired while the session sat idle.
    IdleExpiry,
    /// A request is starting against an already-expired cache (fallback for
    /// when the idle tick never got a chance to warn, e.g. suspended TUI).
    RequestStart,
}

impl StreamingProgress {
    pub(super) fn text_hash(&self) -> u64 {
        if let Some(hash) = self.streaming_text_hash.get() {
            return hash;
        }
        let hash = crate::tui::ui::hash_text_for_cache(&self.streaming_text);
        self.streaming_text_hash.set(Some(hash));
        #[cfg(test)]
        {
            let (calls, bytes) = self.streaming_hash_work.get();
            self.streaming_hash_work
                .set((calls + 1, bytes + self.streaming_text.len()));
        }
        hash
    }

    /// Invalidate before mutable access, including take, split_off and replacement.
    pub(super) fn streaming_text_mut(&mut self) -> &mut String {
        self.streaming_text_hash.set(None);
        &mut self.streaming_text
    }
}

/// Live streaming/turn progress, grouped because these fields reset together.
#[derive(Clone, Debug, Default)]
pub(super) struct StreamingProgress {
    pub(super) streaming_text: String,
    /// Content hash reused between frames. All production writes to the text
    /// must go through `streaming_text_mut`, including reasoning tail edits.
    pub(super) streaming_text_hash: std::cell::Cell<Option<u64>>,
    #[cfg(test)]
    pub(super) streaming_hash_work: std::cell::Cell<(usize, usize)>,
    pub(super) response_output: response_output::ResponseOutput,
    // Live token usage (per turn)
    pub(super) streaming_input_tokens: u64,
    pub(super) streaming_output_tokens: u64,
    pub(super) streaming_cache_read_tokens: Option<u64>,
    pub(super) streaming_cache_creation_tokens: Option<u64>,
    /// Set at the start of each API call; cleared when the call's first usage
    /// report (with input tokens) arrives. The first report of a call replaces
    /// the cache counters wholesale (even with `None`) instead of merging, so
    /// stale cache-read/creation numbers from a previous call can never leak
    /// into the context-size display for a call that reported no cache usage
    /// (issue #441).
    pub(super) streaming_usage_call_reset_pending: bool,
    /// True when the last provider-reported usage no longer describes the
    /// active message list (set when a compaction event is applied). While
    /// stale, `current_stream_context_tokens()` returns `None` so the context
    /// display falls back to the local estimate. Cleared by the next usage
    /// report (issue #441).
    pub(super) streaming_context_stale: bool,
    // Accurate TPS tracking: counts model output generation time, not tool execution.
    /// Set while the provider is generating output tokens (text, reasoning, or tool-call JSON).
    pub(super) streaming_tps_start: Option<Instant>,
    /// Accumulated model-output generation time across agentic loop iterations.
    pub(super) streaming_tps_elapsed: Duration,
    /// Whether incoming provider output-token deltas should contribute to TPS.
    ///
    /// This is enabled while an API call has generated model output, and can stay enabled
    /// briefly after generation ends so late final usage snapshots still count.
    pub(super) streaming_tps_collect_output: bool,
    /// Accumulated output tokens across all API calls in a turn.
    ///
    /// Providers may emit repeated cumulative usage snapshots for a single API call,
    /// so we accumulate per-call deltas to avoid double counting.
    pub(super) streaming_total_output_tokens: u64,
    /// Latest provider output-token snapshot used for TPS display.
    ///
    /// We update this only when newly generated output tokens are observed. That keeps the
    /// displayed TPS anchored to the latest real token sample instead of decaying on every
    /// redraw while no new usage data has arrived.
    pub(super) streaming_tps_observed_output_tokens: u64,
    /// Streaming-only elapsed time corresponding to streaming_tps_observed_output_tokens.
    pub(super) streaming_tps_observed_elapsed: Duration,
}

/// Accumulated session cost and cached per-model pricing.
///
/// Grouped out of [`App`]. `total_cost` accrues across the session; the cached
/// price fields memoize the active model's pricing so they are re-resolved only
/// when `cached_price_model` no longer matches the current model.
#[derive(Clone, Debug, Default)]
pub(super) struct CostState {
    // Total cost in USD (for API-key providers)
    pub(super) total_cost: f32,
    pub(super) remote_call: Option<misc_ui::RemoteCallCost>,
    // Cached pricing (input $/1M tokens, output $/1M tokens)
    pub(super) cached_prompt_price: Option<f32>,
    pub(super) cached_completion_price: Option<f32>,
    // Cached cache-read pricing ($/1M tokens), when known for the active model.
    pub(super) cached_cache_read_price: Option<f32>,
    // Model the cached_*_price values were resolved for, so we re-resolve on switch.
    pub(super) cached_price_model: Option<String>,
}
