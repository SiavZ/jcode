// Purpose: Learn the normal tail gap of implicit-cache providers and flag only real losses.
// Invariants: Flagged misses never train the model and a provider change resets it.
// Outbound module/file tree:
// crates/jcode-base/src/kv_cache_monitor/tail_gap.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/kv_cache_monitor/tail_gap.rs
// └── crates/jcode-base/src/kv_cache_monitor.rs
use super::{MIN_MISSED_TOKENS, min_missed_tokens_for_provider, provider_caches_implicitly};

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
