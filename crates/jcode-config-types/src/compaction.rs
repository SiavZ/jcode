// Purpose: Resolve reactive, proactive and semantic compaction settings for each provider.
// Invariants: Match trimmed provider names without regard to ASCII case and fall back to the global value for each missing field.
// Outbound module/file tree:
// crates/jcode-config-types/src/compaction.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-config-types/src/compaction.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-config-types/src/reasoning_display_defaults_tests.rs
// ├── crates/jcode-protocol/src/protocol_tests/history_events.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/events/session_events.rs
// └── crates/jcode-protocol/src/wire/settings_requests.rs
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Compaction mode
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum CompactionMode {
    /// Compact when context hits a fixed threshold (default)
    #[default]
    Reactive,
    /// Compact early based on predicted token growth rate
    Proactive,
    /// Compact based on semantic topic shifts and relevance scoring
    Semantic,
}

impl CompactionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reactive => "reactive",
            Self::Proactive => "proactive",
            Self::Semantic => "semantic",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "reactive" => Some(Self::Reactive),
            "proactive" => Some(Self::Proactive),
            "semantic" => Some(Self::Semantic),
            _ => None,
        }
    }
}

/// Compaction configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionConfig {
    /// Compaction mode: reactive (default), proactive, or semantic
    pub mode: CompactionMode,

    /// [reactive] Context fraction that starts background compaction.
    pub reactive_threshold: f32,

    /// [reactive] Alternative token threshold, whichever is reached first.
    /// Zero disables the token alternative.
    pub reactive_threshold_tokens: usize,

    /// [proactive] Number of turns to look ahead when projecting token growth
    pub lookahead_turns: usize,

    /// [proactive] EWMA alpha for token growth smoothing (0.0-1.0, higher = more recency bias)
    pub ewma_alpha: f32,

    /// [proactive/semantic] Minimum context fill level (0.0-1.0), alternatively
    /// satisfied by proactive_floor_tokens when that alternative is enabled.
    pub proactive_floor: f32,

    /// [proactive/semantic] Alternative minimum token count. Either this count
    /// or proactive_floor must be reached. Zero disables the token alternative.
    pub proactive_floor_tokens: usize,

    /// [proactive/semantic] Minimum number of token snapshots needed before proactive check
    pub min_samples: usize,

    /// [proactive/semantic] Number of stable turns (no growth) before suppressing proactive compact
    pub stall_window: usize,

    /// [proactive/semantic] Minimum turns between two compactions (cooldown)
    pub min_turns_between_compactions: usize,

    /// [semantic] Cosine similarity threshold below which a topic shift is detected (0.0-1.0)
    pub topic_shift_threshold: f32,

    /// [semantic] Cosine similarity above which a message is kept verbatim (0.0-1.0)
    pub relevance_keep_threshold: f32,

    /// [semantic] Number of recent turns to look at for building the "current goal" embedding
    pub goal_window_turns: usize,

    /// Hard cap on the token budget compaction measures against, regardless of
    /// the model's advertised context window. 0 = no cap (use the model window).
    ///
    /// Every turn re-sends the whole transcript, so on a 1M-window model the
    /// default 80%-of-window trigger lets a session reach ~800k tokens per
    /// request before anything folds. Set this to e.g. 200000 to compact earlier
    /// on large-window providers. This bounds the compaction trigger budget,
    /// not the final request size when recent messages cannot be compacted.
    pub max_context_tokens: usize,

    /// Per-provider threshold overrides keyed by provider name (case-insensitive,
    /// e.g. `gemini`, `claude`, `openai`, `copilot`, `openrouter`, `bedrock`, `cursor`).
    /// Unset fields inside a provider override inherit from the top-level `[compaction]` table.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<String, ProviderCompactionConfig>,
}

/// Per-provider compaction threshold overrides under `[compaction.providers.<name>]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProviderCompactionConfig {
    /// Override `[compaction] reactive_threshold` for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactive_threshold: Option<f32>,

    /// Override `[compaction] reactive_threshold_tokens` for this provider.
    /// Zero disables the absolute token threshold for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reactive_threshold_tokens: Option<usize>,

    /// Override `[compaction] proactive_floor` for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proactive_floor: Option<f32>,

    /// Override `[compaction] proactive_floor_tokens` for this provider.
    /// Zero disables the absolute token floor for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proactive_floor_tokens: Option<usize>,

    /// Override `[compaction] max_context_tokens` for this provider.
    /// Zero disables the cap for this provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_context_tokens: Option<usize>,
}

impl CompactionConfig {
    /// Look up a per-provider override by provider name (case-insensitive).
    pub fn provider_override(&self, provider: &str) -> Option<&ProviderCompactionConfig> {
        let needle = provider.trim();
        if needle.is_empty() {
            return None;
        }
        self.providers
            .iter()
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(needle))
            .map(|(_, value)| value)
    }

    pub fn effective_reactive_threshold(&self, provider: Option<&str>) -> f32 {
        provider
            .and_then(|p| self.provider_override(p))
            .and_then(|o| o.reactive_threshold)
            .unwrap_or(self.reactive_threshold)
    }

    pub fn effective_reactive_threshold_tokens(&self, provider: Option<&str>) -> usize {
        provider
            .and_then(|p| self.provider_override(p))
            .and_then(|o| o.reactive_threshold_tokens)
            .unwrap_or(self.reactive_threshold_tokens)
    }

    pub fn effective_proactive_floor(&self, provider: Option<&str>) -> f32 {
        provider
            .and_then(|p| self.provider_override(p))
            .and_then(|o| o.proactive_floor)
            .unwrap_or(self.proactive_floor)
    }

    pub fn effective_proactive_floor_tokens(&self, provider: Option<&str>) -> usize {
        provider
            .and_then(|p| self.provider_override(p))
            .and_then(|o| o.proactive_floor_tokens)
            .unwrap_or(self.proactive_floor_tokens)
    }

    pub fn effective_max_context_tokens(&self, provider: Option<&str>) -> usize {
        provider
            .and_then(|p| self.provider_override(p))
            .and_then(|o| o.max_context_tokens)
            .unwrap_or(self.max_context_tokens)
    }
}

impl Default for CompactionConfig {
    fn default() -> Self {
        Self {
            mode: CompactionMode::Reactive,
            reactive_threshold: 0.80,
            reactive_threshold_tokens: 400_000,
            lookahead_turns: 15,
            ewma_alpha: 0.3,
            proactive_floor: 0.40,
            proactive_floor_tokens: 150_000,
            min_samples: 3,
            stall_window: 5,
            min_turns_between_compactions: 10,
            topic_shift_threshold: 0.45,
            relevance_keep_threshold: 0.65,
            goal_window_turns: 5,
            max_context_tokens: 0,
            providers: BTreeMap::new(),
        }
    }
}
