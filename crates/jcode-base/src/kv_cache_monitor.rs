// Purpose: Compare request fingerprints and reusable token boundaries to classify cache losses.
// Invariants: Apply provider-specific tail tolerance and distinguish route changes, compaction and UTC rollover before attributing a loss.
// Outbound module/file tree:
// crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/cache_invalidation.rs
// ├── crates/jcode-base/src/kv_cache_monitor/miss.rs
// ├── crates/jcode-base/src/kv_cache_monitor/tests.rs
// └── crates/jcode-base/src/kv_cache_monitor/wire.rs
// Inbound consuming file tree:
// crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/kv_cache_monitor/tests.rs
// ├── crates/jcode-base/src/kv_cache_monitor/tests/provider_tails.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// └── crates/jcode-tui/src/tui/info_widget_swarm.rs
//! Daemon-side KV (prompt) cache miss detection.
//!
//! The TUI historically detected cache misses on its own by diffing request
//! signatures against a baseline. Other clients (Jcode Desktop, SDK users)
//! never saw those alarms. This monitor runs inside the agent so every client
//! receives the same classified `KvCacheMiss` event.
//!
//! Flow per provider request:
//! 1. [`KvCacheMonitor::begin_request`] with the prompt-shape signature just
//!    before the request is sent.
//! 2. [`KvCacheMonitor::finish_request`] with the provider-reported usage once
//!    the stream completes. Returns a [`KvCacheMiss`] when a meaningful part of
//!    the previously cached prefix was not read back.

use std::time::{Duration, Instant};

mod miss;
pub use miss::*;
mod wire;
pub use wire::{CacheEvidence, RequestWire, WireDiagnostics, notice_tags};

/// Misses smaller than this are noise (provider cache block granularity).
pub const MIN_MISSED_TOKENS: u64 = 1_024;

/// OpenAI reports cache reads in 128-token blocks and routinely leaves the
/// last ~1024 tokens of the previous request uncached, so a byte-identical
/// append still shows a 1024-1300 token shortfall. Across ~34k verified
/// prefix-matching websocket continuations, shortfalls cluster just above
/// 1024; treating them as misses produced constant false alarms.
pub const OPENAI_MIN_MISSED_TOKENS: u64 = 2_048;

/// Gemini implicit caching (direct and via Antigravity OAuth) leaves roughly
/// the last ~2K tokens of the previous request uncached. Byte-identical
/// appends with verified unchanged prefixes showed shortfalls of 826-2057
/// tokens (clustered at 2049), which surfaced as constant false `low_read`
/// alarms under the generic 1024 floor.
pub const GEMINI_MIN_MISSED_TOKENS: u64 = 3_072;

/// Prior tail-gap tolerance for a provider identity (`openai`, `OpenAI`, ...).
/// For implicit-cache providers this is only the seed used until
/// [`TailGapModel`] has learned the session's actual tail gap.
pub fn min_missed_tokens_for_provider(provider: &str) -> u64 {
    let provider = provider.trim().to_ascii_lowercase();
    if provider.starts_with("openai") {
        OPENAI_MIN_MISSED_TOKENS
    } else if provider.starts_with("antigravity") || provider.starts_with("gemini") {
        GEMINI_MIN_MISSED_TOKENS
    } else {
        MIN_MISSED_TOKENS
    }
}

/// Providers whose prompt cache is implicit (automatic prefix caching). They
/// never cache up to the exact end of the previous request, so the shortfall
/// against that boundary is a normal tail gap, not a loss. Explicit-breakpoint
/// providers (Anthropic) cache exactly and keep the strict boundary check.
pub fn provider_caches_implicitly(provider: &str) -> bool {
    let provider = provider.trim().to_ascii_lowercase();
    provider.starts_with("openai")
        || provider.starts_with("antigravity")
        || provider.starts_with("gemini")
}

/// Clean tail gaps needed before the learned tolerance replaces the prior.
const TAIL_GAP_MIN_SAMPLES: usize = 4;
const TAIL_GAP_WINDOW: usize = 32;

/// Learns the normal tail gap of an implicit-cache provider and flags only
/// real losses:
/// 1. Regression: the cache read shrank versus the previous request's read.
///    An append-only conversation must read at least as much as last time.
/// 2. Outlier: the gap to the previous boundary exceeds what this session
///    normally shows. This also catches a stalled cache, whose gap keeps
///    growing while reads stay flat.
#[derive(Debug, Clone, Default)]
pub struct TailGapModel {
    provider: String,
    gaps: std::collections::VecDeque<u64>,
    prev_read: Option<u64>,
}

impl TailGapModel {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Allowed gap to the previous boundary before it counts as a miss.
    pub fn tolerance(&self, provider: &str) -> u64 {
        let prior = min_missed_tokens_for_provider(provider);
        if !provider_caches_implicitly(provider) {
            return prior;
        }
        let learned_max = if self.same_provider(provider) {
            self.gaps.iter().copied().max()
        } else {
            None
        };
        match learned_max {
            Some(max) if self.gaps.len() >= TAIL_GAP_MIN_SAMPLES => {
                // Headroom over the largest normal gap, bounded so a run of
                // odd samples can never hide a real loss.
                (max + (max / 4).max(512)).clamp(MIN_MISSED_TOKENS, prior * 4)
            }
            Some(max) => prior.max(max + 512).min(prior * 4),
            None => prior,
        }
    }

    /// Whether a shortfall of `expected - read` is a real cache loss.
    pub fn is_miss(&self, provider: &str, expected: u64, read: u64) -> bool {
        let missed = expected.saturating_sub(read);
        if missed < MIN_MISSED_TOKENS {
            return false;
        }
        if !provider_caches_implicitly(provider) {
            return missed >= min_missed_tokens_for_provider(provider);
        }
        if self.same_provider(provider)
            && let Some(prev) = self.prev_read
            && read.saturating_add(MIN_MISSED_TOKENS) <= prev
        {
            return true;
        }
        missed > self.tolerance(provider)
    }

    /// Record a completed request. Flagged misses never train the model.
    pub fn observe(&mut self, provider: &str, expected: u64, read: u64, flagged: bool) {
        if !self.same_provider(provider) {
            self.reset();
            self.provider = provider.to_string();
        }
        if !flagged && expected > 0 && provider_caches_implicitly(provider) {
            self.gaps.push_back(expected.saturating_sub(read));
            if self.gaps.len() > TAIL_GAP_WINDOW {
                self.gaps.pop_front();
            }
        }
        self.prev_read = Some(read);
    }

    fn same_provider(&self, provider: &str) -> bool {
        self.provider == provider
    }
}

/// Whether a provider drops its conversation prompt cache when the UTC date
/// changes. Observed on Anthropic: every session whose consecutive requests
/// straddle 00:00 UTC reads back only the tools/system prefix, even seconds
/// apart with a byte-identical prefix. (15 of 15 such straddles missed across
/// four days of logs, versus ~2% of same-day requests.) The harness cannot
/// avoid it, so such misses are attributed instead of reported as unexplained.
pub fn provider_rolls_cache_daily(provider: &str) -> bool {
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "anthropic" | "claude"
    )
}

/// UTC calendar day number, used to detect the provider's daily cache rollover.
pub fn utc_day_now() -> i64 {
    utc_day_of(std::time::SystemTime::now())
}

pub fn utc_day_of(time: std::time::SystemTime) -> i64 {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => (elapsed.as_secs() / 86_400) as i64,
        Err(before) => -((before.duration().as_secs() / 86_400) as i64) - 1,
    }
}

/// Prompt-shape signature for one provider request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestSignature {
    pub system_static_hash: u64,
    pub tools_hash: u64,
    pub tool_count: usize,
    pub messages_hash: u64,
    pub message_hashes: Vec<u64>,
    pub message_count: usize,
}

impl RequestSignature {
    /// Positive evidence requires complete per-message fingerprints, not an
    /// absent signature or an aggregate-hash fallback.
    pub fn checked_prefix_unchanged(&self, previous: &RequestSignature) -> bool {
        previous.message_count > 0
            && previous.system_static_hash != 0
            && previous.tools_hash != 0
            && previous.message_hashes.len() == previous.message_count
            && self.message_hashes.len() == self.message_count
            && self.system_static_hash == previous.system_static_hash
            && self.tools_hash == previous.tools_hash
            && self.tool_count == previous.tool_count
            && self.extends(previous)
    }

    /// Whether `self` extends `previous` without modifying earlier messages.
    pub fn extends(&self, previous: &RequestSignature) -> bool {
        if previous.message_count > self.message_count {
            return false;
        }
        if !previous.message_hashes.is_empty() && !self.message_hashes.is_empty() {
            return self.message_hashes.len() >= previous.message_hashes.len()
                && self.message_hashes[..previous.message_hashes.len()] == previous.message_hashes;
        }
        previous.message_count == self.message_count && previous.messages_hash == self.messages_hash
    }
}

/// Provider identity and cache retention for one request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestRoute {
    pub provider: String,
    pub model: String,
    pub upstream_provider: Option<String>,
    /// OAuth account label bound to the request, when the route is account-scoped.
    /// Provider prompt caches are per account, so a failover to another
    /// account (for example after a 429) always starts cold.
    pub account: Option<String>,
    /// Expected cache retention in seconds, when known.
    pub cache_ttl_secs: Option<u64>,
    /// Whether `cache_ttl_secs` is only an estimate (never treat as hard expiry).
    pub ttl_is_estimate: bool,
}

#[derive(Debug, Clone)]
struct Baseline {
    route: RequestRoute,
    signature: RequestSignature,
    wire: RequestWire,
    reusable_cache_tokens: u64,
    completed_at: Instant,
    /// UTC day on which the baseline request was sent (its cache was written).
    utc_day: i64,
}

#[derive(Debug, Clone)]
struct Pending {
    route: RequestRoute,
    signature: RequestSignature,
    wire: RequestWire,
    provider_compaction: bool,
    utc_day: i64,
    started_at: Instant,
}

/// Per-session miss detector. Reset whenever the provider-facing transcript is
/// intentionally replaced (compaction, rewind, clear).
#[derive(Debug, Clone, Default)]
pub struct KvCacheMonitor {
    baseline: Option<Baseline>,
    pending: Option<Pending>,
    tail: TailGapModel,
}

impl KvCacheMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.baseline = None;
        self.pending = None;
        self.tail.reset();
    }

    pub fn begin_request(&mut self, route: RequestRoute, signature: RequestSignature) {
        self.begin_request_on_day(route, signature, utc_day_now());
    }

    /// [`Self::begin_request`] with an explicit UTC day (for tests).
    pub fn begin_request_on_day(
        &mut self,
        route: RequestRoute,
        signature: RequestSignature,
        utc_day: i64,
    ) {
        self.pending = Some(Pending {
            route,
            signature,
            provider_compaction: false,
            wire: RequestWire::default(),
            utc_day,
            started_at: Instant::now(),
        });
    }

    pub fn observe_wire(&mut self, observation: jcode_message_types::cache::CacheObservation) {
        if let Some(pending) = &mut self.pending {
            pending
                .wire
                .observe(observation, self.baseline.as_ref().map(|b| &b.wire));
        }
    }

    pub fn note_connection(&mut self, connection: &str) -> Option<CacheEvidence> {
        let wire = &mut self.pending.as_mut()?.wire.diagnostics;
        wire.connection(connection);
        (wire.evidence != CacheEvidence::default()).then_some(wire.evidence)
    }

    /// Mark compaction evidenced by the completed provider stream, not by a
    /// guessed token-count drop. This applies only to the current request.
    pub fn note_provider_compaction(&mut self) {
        if let Some(pending) = self.pending.as_mut() {
            pending.provider_compaction = true;
        }
    }

    /// Record completed usage. `reusable_cache_tokens` is the reusable cache
    /// boundary (read plus write, excluding uncached input for split accounting).
    /// `read_tokens` is `None` when the provider did not report cache reads,
    /// which is never treated as a miss.
    pub fn finish_request(
        &mut self,
        reusable_cache_tokens: u64,
        read_tokens: Option<u64>,
    ) -> Option<KvCacheMiss> {
        let pending = self.pending.take()?;
        let miss = self
            .baseline
            .as_ref()
            .and_then(|baseline| classify(baseline, &pending, read_tokens, &self.tail));
        if let (Some(baseline), Some(read)) = (self.baseline.as_ref(), read_tokens) {
            self.tail.observe(
                &pending.route.provider,
                baseline.reusable_cache_tokens,
                read,
                miss.is_some(),
            );
        }
        if reusable_cache_tokens > 0 {
            self.baseline = Some(Baseline {
                route: pending.route,
                signature: pending.signature,
                wire: pending.wire,
                reusable_cache_tokens,
                completed_at: Instant::now(),
                utc_day: pending.utc_day,
            });
        } else {
            // A completed request supersedes the previous prefix. A missing
            // or zero boundary cannot predict a later read or refresh its TTL.
            self.baseline = None;
        }
        miss
    }
}

fn classify(
    baseline: &Baseline,
    pending: &Pending,
    read_tokens: Option<u64>,
    tail: &TailGapModel,
) -> Option<KvCacheMiss> {
    let read_tokens = read_tokens?;
    let expected = baseline.reusable_cache_tokens;
    if expected == 0 {
        return None;
    }
    let missed = expected.saturating_sub(read_tokens);
    if !tail.is_miss(&pending.route.provider, expected, read_tokens) {
        return None;
    }
    let reason = reason(baseline, pending, read_tokens)?;
    let documented_cause = if reason == MissReason::Compaction {
        Some("provider_auto_compaction".to_string())
    } else if reason == MissReason::DailyRollover {
        Some("provider_daily_rollover".to_string())
    } else {
        reason
            .harness_caused()
            .then(|| crate::cache_invalidation::most_recent_since(baseline.completed_at))
            .flatten()
            .map(|cause| cause.source.to_string())
    };
    let (old, new) = (&baseline.route, &pending.route);
    let detail = describe_miss(
        reason,
        &MissContext {
            old_provider: &old.provider,
            new_provider: &new.provider,
            old_model: &old.model,
            new_model: &new.model,
            old_account: old.account.as_deref(),
            new_account: new.account.as_deref(),
            old_upstream: old.upstream_provider.as_deref(),
            new_upstream: new.upstream_provider.as_deref(),
            idle_secs: Some(
                pending
                    .started_at
                    .saturating_duration_since(baseline.completed_at)
                    .as_secs(),
            ),
            ttl_secs: old.cache_ttl_secs,
            ttl_is_estimate: old.ttl_is_estimate,
            expected_tokens: expected,
            read_tokens,
            first_changed_message: pending
                .signature
                .message_hashes
                .iter()
                .zip(baseline.signature.message_hashes.iter())
                .position(|(a, b)| a != b),
        },
    );
    let wire = pending.wire.diagnostics;
    let detail = wire
        .change_detail(reason)
        .map(str::to_owned)
        .unwrap_or(detail);
    Some(KvCacheMiss {
        reason,
        wire,
        prefix_unchanged: matches!(reason, MissReason::LowRead | MissReason::ZeroRead)
            && pending
                .signature
                .checked_prefix_unchanged(&baseline.signature),
        expected_tokens: expected,
        read_tokens,
        missed_tokens: missed,
        documented_cause,
        detail,
    })
}

fn reason(baseline: &Baseline, pending: &Pending, read: u64) -> Option<MissReason> {
    let (old, new) = (&baseline.route, &pending.route);
    if old.provider != new.provider {
        return Some(MissReason::ProviderSwitch);
    }
    if old.account.is_some() && new.account.is_some() && old.account != new.account {
        return Some(MissReason::AccountSwitch);
    }
    if old.model != new.model {
        return Some(MissReason::ModelSwitch);
    }
    if old.upstream_provider.is_some()
        && new.upstream_provider.is_some()
        && old.upstream_provider != new.upstream_provider
    {
        return Some(MissReason::UpstreamSwitch);
    }
    if let Some(ttl) = old.cache_ttl_secs
        && !old.ttl_is_estimate
        && baseline.completed_at.elapsed() >= Duration::from_secs(ttl)
    {
        return Some(MissReason::Expired);
    }
    let (prev, cur) = (&baseline.signature, &pending.signature);
    if prev.system_static_hash != cur.system_static_hash {
        return Some(MissReason::SystemChanged);
    }
    if prev.tools_hash != cur.tools_hash || prev.tool_count != cur.tool_count {
        return Some(MissReason::ToolsChanged);
    }
    // Route, expiry, system and tools changes remain independently actionable.
    // Native compaction explains a transcript-prefix or cache-read loss only.
    if pending.provider_compaction {
        return Some(MissReason::Compaction);
    }
    if let Some(change) = pending.wire.diagnostics.changed() {
        return Some(change);
    }
    if !cur.extends(prev) {
        return Some(MissReason::PrefixChanged);
    }
    // Harness-caused changes above stay visible as bugs. Only an otherwise
    // clean append that straddles 00:00 UTC is attributed to the provider.
    if baseline.utc_day != pending.utc_day && provider_rolls_cache_daily(&new.provider) {
        return Some(MissReason::DailyRollover);
    }
    if read == 0 {
        return Some(MissReason::ZeroRead);
    }
    // The absolute tolerance was already checked against the reusable boundary.
    // A large warm prefix must not hide a real small cache loss.
    Some(MissReason::LowRead)
}

#[cfg(test)]
mod tests;
