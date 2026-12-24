// Purpose: Represent usage windows, cache counters, dirty files, commits and ambient status for a widget snapshot.
// Invariants: An exhausted limit reports 100 percent. Cache ratios require nonzero denominators and follow the provider accounting convention.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/app/cache_usage.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_output.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime_turn_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_reports.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/cache_yield.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_golden.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_identity.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_tests.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_tests.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_facts.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_layout.rs
// ├── crates/jcode-tui/src/tui/ui_input/overscroll_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-tui/src/tui/ui_tests/cloud_directories.rs
// ├── crates/jcode-tui/src/tui/ui_tests/info_dock.rs
// └── crates/jcode-tui/src/tui/ui_tests/swarm_buffer/status_line.rs
use crate::ambient::AmbientStatus;

/// Which provider the usage info is for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageProvider {
    #[default]
    None,
    /// Anthropic/Claude OAuth (shows subscription usage)
    Anthropic,
    /// OpenAI/Codex OAuth (shows subscription usage)
    OpenAI,
    /// OpenRouter/API-key providers (shows token costs)
    CostBased,
    /// GitHub Copilot (shows session token counts, no cost)
    Copilot,
}

impl UsageProvider {
    pub fn label(&self) -> &'static str {
        match self {
            UsageProvider::None => "",
            UsageProvider::Anthropic => "Anthropic",
            UsageProvider::OpenAI => "OpenAI",
            UsageProvider::CostBased => "",
            UsageProvider::Copilot => "Copilot",
        }
    }
}

/// Authentication method used to access the model
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthMethod {
    #[default]
    Unknown,
    /// Generic API key auth for API-backed providers without a provider-specific auth widget variant
    ApiKey,
    /// Anthropic OAuth (Claude Code CLI style)
    AnthropicOAuth,
    /// Anthropic API key
    AnthropicApiKey,
    /// OpenAI OAuth (Codex style)
    OpenAIOAuth,
    /// OpenAI API key
    OpenAIApiKey,
    /// OpenRouter API key
    OpenRouterApiKey,
    /// OpenCode API key
    OpenCodeApiKey,
    /// GitHub Copilot OAuth
    CopilotOAuth,
    /// Google Gemini OAuth
    GeminiOAuth,
}

/// Subscription limits or session token usage for the info widget.
#[derive(Debug, Default, Clone)]
pub struct UsageInfo {
    /// Which provider this usage is for
    pub provider: UsageProvider,
    /// Primary subscription window label. OpenAI reports this dynamically.
    pub primary_limit_label: Option<String>,
    /// Primary window utilization (0.0-1.0) - for OAuth providers
    pub five_hour: f32,
    /// Primary reset timestamp (RFC3339), if known
    pub five_hour_resets_at: Option<String>,
    /// Secondary subscription window label, when one exists.
    pub secondary_limit_label: Option<String>,
    /// Secondary window utilization (0.0-1.0) - for OAuth providers
    pub seven_day: f32,
    /// Secondary reset timestamp (RFC3339), if known
    pub seven_day_resets_at: Option<String>,
    /// Codex Spark window utilization (0.0-1.0), if available
    pub spark: Option<f32>,
    /// Codex Spark reset timestamp (RFC3339), if known
    pub spark_resets_at: Option<String>,
    /// Total cost in USD - for API-key providers (OpenRouter, direct API key)
    pub total_cost: f32,
    /// Unreported output only. A display hint, never part of recorded spend.
    pub estimated_output_cost: f32,
    /// Input tokens used - for cost calculation
    pub input_tokens: u64,
    /// Output tokens used - for cost calculation
    pub output_tokens: u64,
    /// Only some token counts were reported. A zero may mean missing data.
    pub tokens_partial: bool,
    /// Cache read tokens (from cache, cheaper) - for API-key providers
    pub cache_read_tokens: Option<u64>,
    /// Cache write tokens (creating cache, more expensive) - for API-key providers
    pub cache_write_tokens: Option<u64>,
    /// Output tokens per second (live streaming)
    pub output_tps: Option<f32>,
    /// Complete API cost (independent of token visibility) or a fetched quota snapshot.
    pub available: bool,
    /// The provider's last known windows remain useful during a failed refresh.
    pub stale: bool,
    /// A request was rejected for a usage limit, even without a fresh snapshot.
    pub limit_reached: bool,
    /// Masked OAuth email (e.g. `j***5@gmail.com`), or `cached` while the
    /// first live limits are pending. Never holds an unmasked address.
    pub account_hint: Option<String>,
}

/// Session-level KV cache telemetry for providers that report cache usage.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CacheHitInfo {
    /// Sum of per-request full prompt sizes, never inferred from aggregate counters.
    pub prompt_tokens: Option<u64>,
    pub last_prompt_tokens: Option<u64>,
    /// Input tokens from completed API requests that included explicit cache telemetry.
    pub reported_input_tokens: u64,
    /// Tokens read from provider KV/prefix cache across this session.
    pub read_tokens: u64,
    /// Tokens written/created in provider cache across this session, when reported.
    pub creation_tokens: u64,
    /// Approximate reusable prefix tokens expected to be cache-readable.
    pub optimal_input_tokens: u64,
    /// Cache reads in the same scope as `optimal_input_tokens` (live requests
    /// only when resumed history is present). `None` means `read_tokens`.
    pub optimal_read_tokens: Option<u64>,
    /// Input tokens from the latest completed request with cache telemetry.
    pub last_reported_input_tokens: Option<u64>,
    /// Cached input tokens read on the latest completed request with cache telemetry.
    pub last_read_tokens: Option<u64>,
    /// Tokens written/created in provider cache on the latest completed request.
    pub last_creation_tokens: Option<u64>,
    /// Approximate reusable prefix tokens expected on the latest completed request.
    pub last_optimal_input_tokens: Option<u64>,
    /// Recent attributed misses with estimated cacheable tokens not read.
    pub miss_attributions: Vec<CacheMissAttribution>,
}

/// Effective prompt size to use as the denominator for cache-hit ratios.
///
/// Providers report `input_tokens` differently:
/// - Anthropic/Claude (split accounting): `input` is the *uncached remainder*,
///   while cache-read and cache-creation tokens are reported separately, so the
///   true prompt size is `input + read + creation`.
/// - OpenAI-style (subset accounting): cached tokens are already counted inside
///   `input`, so the prompt size is just `input`.
///
/// Resolve the accounting while the request's provider identity is still known.
pub fn effective_prompt_tokens(provider: &str, input: u64, read: u64, creation: u64) -> u64 {
    crate::compaction::effective_context_tokens_from_usage(
        provider,
        input,
        Some(read),
        Some(creation),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheMissAttribution {
    pub turn_number: usize,
    pub call_index: u16,
    pub missed_tokens: u64,
    pub reason: String,
}

impl CacheHitInfo {
    /// Fraction of the session's prompt tokens that were served from cache.
    pub fn hit_ratio(&self) -> Option<f32> {
        let denominator = self.prompt_tokens?;
        if denominator == 0 {
            None
        } else {
            Some((self.read_tokens as f32 / denominator as f32).clamp(0.0, 1.0))
        }
    }

    /// Fraction of the previously-cacheable prompt that was actually reused
    /// (read_tokens vs. the prior request's full prompt).
    pub fn optimal_ratio(&self) -> Option<f32> {
        if self.optimal_input_tokens == 0 {
            None
        } else {
            let read = self.optimal_read_tokens.unwrap_or(self.read_tokens);
            Some((read as f32 / self.optimal_input_tokens as f32).clamp(0.0, 1.0))
        }
    }

    pub fn last_ratio(&self) -> Option<f32> {
        let denominator = self.last_prompt_tokens?;
        if denominator == 0 {
            None
        } else {
            Some((self.last_read_tokens? as f32 / denominator as f32).clamp(0.0, 1.0))
        }
    }

    pub fn last_optimal_ratio(&self) -> Option<f32> {
        let optimal = self.last_optimal_input_tokens?;
        if optimal == 0 {
            None
        } else {
            Some((self.last_read_tokens? as f32 / optimal as f32).clamp(0.0, 1.0))
        }
    }
}

impl UsageInfo {
    /// Token reports remain useful even when a call could not be priced.
    pub(in crate::tui) fn should_render(&self) -> bool {
        self.available
            || self.limit_reached
            || (self.provider == UsageProvider::CostBased
                && (self.tokens_partial || self.input_tokens > 0 || self.output_tokens > 0))
    }

    /// Never present a subtotal (including a default zero) as a session price.
    pub(in crate::tui) fn token_caveat(&self) -> Option<&'static str> {
        if self.tokens_partial {
            return Some("partial tokens");
        }
        let priced = self.available
            && self.total_cost >= 0.0
            && self.estimated_output_cost >= 0.0
            && (self.total_cost + self.estimated_output_cost).is_finite();
        (self.provider == UsageProvider::CostBased && !priced).then_some("price unknown")
    }

    /// Return the highest usage percentage, treating a rejected request as exhausted.
    pub fn max_usage_pct(&self) -> u8 {
        if self.limit_reached {
            return 100;
        }
        let five_hr = (self.five_hour * 100.0).round().clamp(0.0, 100.0) as u8;
        let seven_day = (self.seven_day * 100.0).round().clamp(0.0, 100.0) as u8;
        let spark = self
            .spark
            .map(|v| (v * 100.0).round().clamp(0.0, 100.0) as u8)
            .unwrap_or(0);
        five_hr.max(seven_day).max(spark)
    }
}

/// Git repository status for the info widget
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GitInfo {
    pub branch: String,
    pub modified: usize,
    pub staged: usize,
    pub untracked: usize,
    pub ahead: usize,
    pub behind: usize,
    /// First few dirty paths with their porcelain status (capped).
    pub dirty_files: Vec<DirtyFile>,
    /// Total number of dirty paths, including those beyond the cap.
    pub dirty_total: usize,
    /// Lines added across all dirty files (text files only).
    pub added_total: usize,
    /// Lines removed across all dirty files (text files only).
    pub removed_total: usize,
    /// Absolute repository root, used to match agent-edited paths.
    pub repo_root: Option<std::path::PathBuf>,
    /// Most recent commits on HEAD, newest first.
    pub recent_commits: Vec<RecentCommit>,
}

/// One commit for the Commits widget.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecentCommit {
    /// Abbreviated hash.
    pub hash: String,
    pub subject: String,
    /// Committer time, seconds since the Unix epoch.
    pub timestamp: i64,
    /// Not yet on the upstream branch.
    pub unpushed: bool,
    pub added: Option<usize>,
    pub removed: Option<usize>,
}

/// One dirty path from `git status --porcelain`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirtyFile {
    /// Single-letter status shown in the Changes widget: `M`, `A`, `D`, `R`,
    /// `U` (conflict), or `?` (untracked).
    pub status: char,
    pub path: String,
    /// Lines added, `None` for binary or unknown.
    pub added: Option<usize>,
    /// Lines removed, `None` for binary or unknown.
    pub removed: Option<usize>,
    /// Last modification time, used for newest-first ordering.
    pub modified_at: Option<std::time::SystemTime>,
}

impl DirtyFile {
    pub fn new(status: char, path: impl Into<String>) -> Self {
        Self {
            status,
            path: path.into(),
            ..Default::default()
        }
    }

    pub fn with_lines(mut self, added: usize, removed: usize) -> Self {
        self.added = Some(added);
        self.removed = Some(removed);
        self
    }
}

impl GitInfo {
    pub fn is_interesting(&self) -> bool {
        self.modified > 0
            || self.staged > 0
            || self.untracked > 0
            || self.ahead > 0
            || self.behind > 0
    }
}

/// Ambient mode status data for the info widget
#[derive(Debug, Clone)]
pub struct AmbientWidgetData {
    pub show_widget: bool,
    pub status: AmbientStatus,
    pub queue_count: usize,
    pub next_queue_preview: Option<String>,
    pub reminder_count: usize,
    pub next_reminder_preview: Option<String>,
    pub last_run_ago: Option<String>,
    pub last_summary: Option<String>,
    pub next_wake: Option<String>,
    pub next_reminder_wake: Option<String>,
    pub budget_percent: Option<f32>,
}
