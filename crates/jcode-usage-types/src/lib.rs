// Purpose: Normalize token buckets, represent provider limits and aggregate and rank local model observations.
// Invariants: Subtract cached tokens only from inclusive input and saturate at zero. Keep counts monotonic within each tracking epoch and selections separate.
// Outbound module/file tree:
// crates/jcode-usage-types/src/lib.rs
// ├── crates/jcode-usage-types/src/onboarding_events.rs
// ├── crates/jcode-usage-types/src/openai_credits.rs
// ├── crates/jcode-usage-types/src/session_events.rs
// ├── crates/jcode-usage-types/src/telemetry.rs
// ├── external: serde [runtime]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-usage-types/src/lib.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/copilot_usage.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/provider/pricing.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-base/src/usage/anthropic_fetch.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/antigravity.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-base/src/usage/banked.rs
// ├── crates/jcode-base/src/usage/cache_snapshot_tests.rs
// ├── crates/jcode-base/src/usage/claude_code.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/key_quotas.rs
// ├── crates/jcode-base/src/usage/local_activity.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-base/src/usage/openai_helpers.rs
// ├── crates/jcode-base/src/usage/openai_reset/tests.rs
// ├── crates/jcode-base/src/usage/provider_fetch.rs
// ├── crates/jcode-base/src/usage/reports.rs
// ├── crates/jcode-base/src/usage/reset_hint_tests.rs
// ├── crates/jcode-base/src/usage/saved_accounts.rs
// ├── crates/jcode-base/src/usage/snapshots.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-base/src/usage/tests/windows.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-harness-api/src/events/payloads.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib_project_profile.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/onboarding_trace.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/session_outcome.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// ├── crates/jcode-telemetry-core/src/tests/fixtures.rs
// ├── crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-tui-usage-overlay/src/lib.rs
// ├── crates/jcode-tui-usage-overlay/src/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_usage.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
// └── crates/jcode-tui/src/tui/ui_input/notification_tests.rs
#![deny(unsafe_code)]
use serde::{Deserialize, Serialize};

mod onboarding_events;
mod openai_credits;
mod session_events;
mod telemetry;
pub use onboarding_events::*;
pub use openai_credits::OpenAiCredits;
pub use session_events::*;
pub use telemetry::*;

/// Native prompt counters may include cache reads and writes. Normalized
/// counters (including usage_report v2) are always disjoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputTokenAccounting {
    Inclusive,
    Disjoint,
}

impl InputTokenAccounting {
    /// Identify native counters by transport, even when a router serves Claude.
    pub fn for_provider(provider: &str) -> Option<Self> {
        match provider.trim().to_ascii_lowercase().split(':').next()? {
            "openai" | "openai-api" | "codex" | "openai-compatible" | "azure-openai"
            | "openrouter" | "gemini" | "antigravity" | "copilot" | "google" | "xai" | "groq"
            | "cerebras" | "deepseek" | "moonshot" | "zai" | "minimax" | "mistral" | "ollama" => {
                Some(Self::Inclusive)
            }
            "anthropic" | "claude" | "claude-code" | "bedrock" => Some(Self::Disjoint),
            _ => None,
        }
    }

    /// Local estimates also accept display labels and infer unknown transports
    /// from the counters. Telemetry keeps unknown input unchanged.
    pub fn for_native_usage(provider: &str, input: u64, read: u64, write: u64) -> Self {
        Self::for_provider(provider).unwrap_or_else(|| {
            let label = provider.to_ascii_lowercase();
            if label.contains("openai") || label.contains("codex") {
                Self::Inclusive
            } else if label.contains("anthropic")
                || label.contains("claude")
                || write > 0
                || read > input
            {
                Self::Disjoint
            } else {
                Self::Inclusive
            }
        })
    }

    pub fn uncached_input(self, input: u64, read: u64, write: u64) -> u64 {
        match self {
            Self::Inclusive => input.saturating_sub(read).saturating_sub(write),
            Self::Disjoint => input,
        }
    }
}

#[cfg(test)]
#[test]
fn raw_and_normalized_input_count_each_bucket_once() {
    let native = InputTokenAccounting::for_provider("OpenRouter").unwrap();
    let fresh = native.uncached_input(100, 60, 10);
    assert_eq!(fresh, 30);
    assert_eq!(native.uncached_input(10, 60, u64::MAX), 0);
    assert_eq!(
        InputTokenAccounting::Disjoint.uncached_input(fresh, 60, 10),
        30
    );
    assert_eq!(
        InputTokenAccounting::for_provider("claude:api-key")
            .unwrap()
            .uncached_input(100, 60, 10),
        100
    );
}

/// Read-only banked reset metadata from the ChatGPT usage response, pinned to
/// the login whose usage was fetched. `None` label denotes the default scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAiResetCredits {
    pub available_count: u64,
    /// One expiry per available reset, in RFC3339. Missing entries are unknown.
    pub available_expirations: Vec<Option<String>>,
    pub account_label: Option<String>,
    pub ordinary_usage_allowed: Option<bool>,
}

/// Read-only Claude session-limit reset offer (the `/limit-reset` program),
/// pinned to the login whose usage was fetched. `None` label is the default
/// scope. Only fetched at the five-hour wall, where the offer applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnthropicLimitResetOffer {
    pub account_label: Option<String>,
    /// The server says a reset can be claimed right now.
    pub available: bool,
    /// RFC3339 time the next reset becomes available when one was spent.
    pub next_available_at: Option<String>,
    pub resets_per_week: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ProviderUsage {
    /// Stable activity ledger key. Never render this as account identity.
    pub oauth_source_key: Option<String>,
    pub provider_name: String,
    pub limits: Vec<UsageLimit>,
    pub extra_info: Vec<(String, String)>,
    pub hard_limit_reached: bool,
    pub openai_credits: Option<OpenAiCredits>,
    pub openai_reset_credits: Option<OpenAiResetCredits>,
    pub anthropic_limit_reset: Option<AnthropicLimitResetOffer>,
    pub error: Option<String>,
    /// When jcode last successfully used this login/credential (unix seconds).
    /// Drives most-recently-used-first ordering in `/usage`. `None` sorts last.
    pub last_used_unix_secs: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct UsageLimit {
    pub name: String,
    pub usage_percent: f32,
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ProviderUsageProgress {
    pub results: Vec<ProviderUsage>,
    pub completed: usize,
    pub total: usize,
    pub done: bool,
    pub from_cache: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CopilotUsageTracker {
    pub today: DayUsage,
    pub month: MonthUsage,
    pub all_time: AllTimeUsage,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DayUsage {
    pub date: String,
    pub requests: u64,
    pub premium_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MonthUsage {
    pub month: String,
    pub requests: u64,
    pub premium_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AllTimeUsage {
    pub requests: u64,
    pub premium_requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Local usage of one model route, aggregated across reasoning efforts.
///
/// `count` is the number of agent turns with at least one persisted assistant
/// response on this route. Tool continuations in the same turn count once.
/// Tracking is prospective, not an estimate of all-time usage. Picker selections
/// are a separate legacy signal and never contribute to the tracked-turn count.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ModelUsage {
    pub count: u64,
    pub last_used_unix_secs: Option<u64>,
    pub tracking_started_unix_secs: Option<u64>,
    pub selection_count: u64,
    pub last_selected_unix_secs: Option<u64>,
}

impl ModelUsage {
    /// Merge a possibly delayed observation from another session. Counts cannot
    /// regress within one tracking epoch. A newer epoch represents a new ledger.
    pub fn merge_observation(&mut self, observed: &Self) {
        if observed.tracking_started_unix_secs > self.tracking_started_unix_secs {
            self.count = observed.count;
            self.last_used_unix_secs = observed.last_used_unix_secs;
            self.tracking_started_unix_secs = observed.tracking_started_unix_secs;
        } else if observed.tracking_started_unix_secs == self.tracking_started_unix_secs {
            self.count = self.count.max(observed.count);
            self.last_used_unix_secs = self.last_used_unix_secs.max(observed.last_used_unix_secs);
        }
        self.selection_count = self.selection_count.max(observed.selection_count);
        self.last_selected_unix_secs = self
            .last_selected_unix_secs
            .max(observed.last_selected_unix_secs);
    }
}

/// Compare usage best-first for `sort_by`. Callers should apply search relevance
/// first and a stable model/route identity tie-breaker afterwards. Missing usage
/// means unknown, not never used. Historical selections seed unused routes.
pub fn compare_model_usage(a: Option<&ModelUsage>, b: Option<&ModelUsage>) -> std::cmp::Ordering {
    let key = |usage: Option<&ModelUsage>| {
        usage.map(|u| {
            (
                u.count,
                u.last_used_unix_secs,
                u.selection_count,
                u.last_selected_unix_secs,
            )
        })
    };
    key(b).cmp(&key(a))
}

#[cfg(test)]
mod model_usage_tests {
    use super::*;
    #[test]
    fn observations_are_monotonic_until_a_new_tracking_epoch() {
        let mut usage = ModelUsage {
            count: 4,
            last_used_unix_secs: Some(50),
            tracking_started_unix_secs: Some(10),
            selection_count: 9,
            last_selected_unix_secs: Some(8),
        };
        usage.merge_observation(&ModelUsage {
            count: 2,
            last_used_unix_secs: Some(30),
            tracking_started_unix_secs: Some(10),
            ..Default::default()
        });
        assert_eq!(usage.count, 4);
        assert_eq!(usage.last_used_unix_secs, Some(50));
        usage.merge_observation(&ModelUsage {
            count: 1,
            last_used_unix_secs: Some(60),
            tracking_started_unix_secs: Some(55),
            ..Default::default()
        });
        assert_eq!(usage.count, 1);
        assert_eq!(usage.selection_count, 9);
        usage.merge_observation(&ModelUsage {
            count: 100,
            tracking_started_unix_secs: Some(10),
            ..Default::default()
        });
        assert_eq!(usage.count, 1);
        assert_eq!(usage.last_used_unix_secs, Some(60));
    }

    #[test]
    fn usage_order_prefers_turns_then_recency_then_historical_selections() {
        let popular = ModelUsage {
            count: 2,
            last_used_unix_secs: Some(10),
            ..Default::default()
        };
        let recent = ModelUsage {
            count: 1,
            last_used_unix_secs: Some(20),
            ..Default::default()
        };
        let legacy = ModelUsage {
            selection_count: 100,
            last_selected_unix_secs: Some(30),
            ..Default::default()
        };
        let unused = ModelUsage::default();
        let mut entries = vec![
            None,
            Some(&unused),
            Some(&legacy),
            Some(&recent),
            Some(&popular),
        ];
        entries.sort_by(|a, b| compare_model_usage(*a, *b));
        assert_eq!(
            entries,
            vec![
                Some(&popular),
                Some(&recent),
                Some(&legacy),
                Some(&unused),
                None
            ]
        );
        assert!(compare_model_usage(Some(&popular), Some(&popular)).is_eq());
        let newer = ModelUsage {
            last_used_unix_secs: Some(11),
            ..popular.clone()
        };
        assert!(compare_model_usage(Some(&newer), Some(&popular)).is_lt());
    }

    #[test]
    fn usage_dto_defaults_missing_metadata_without_inventing_history() {
        let usage: ModelUsage = serde_json::from_str("{}").unwrap();
        assert_eq!(usage, ModelUsage::default());
        assert_eq!(usage.tracking_started_unix_secs, None);
    }
}

#[cfg(test)]
mod telemetry_helper_tests {
    use super::*;

    #[test]
    fn classifies_known_tool_categories() {
        assert_eq!(
            classify_telemetry_tool_category("agentgrep"),
            TelemetryToolCategory::ReadSearch
        );
        assert_eq!(
            classify_telemetry_tool_category("apply_patch"),
            TelemetryToolCategory::Write
        );
        assert_eq!(
            classify_telemetry_tool_category("todo"),
            TelemetryToolCategory::Todo
        );
        assert_eq!(
            classify_telemetry_tool_category("todowrite"),
            TelemetryToolCategory::Todo
        );
        assert_eq!(
            classify_telemetry_tool_category("mcp__github__issue"),
            TelemetryToolCategory::Mcp
        );
    }

    #[test]
    fn derives_workflow_flags_from_counts() {
        let chat = telemetry_workflow_flags_from_counts(TelemetryWorkflowCounts {
            had_user_prompt: true,
            ..TelemetryWorkflowCounts::default()
        });
        assert!(chat.chat_only);

        let coding = telemetry_workflow_flags_from_counts(TelemetryWorkflowCounts {
            had_user_prompt: true,
            tool_cat_write: 1,
            tests_run: 1,
            ..TelemetryWorkflowCounts::default()
        });
        assert!(!coding.chat_only);
        assert!(coding.coding_used);
        assert!(coding.tests_used);
    }

    #[test]
    fn session_end_reason_labels_are_stable() {
        assert_eq!(SessionEndReason::NormalExit.as_str(), "normal_exit");
        assert_eq!(SessionEndReason::Disconnect.as_str(), "disconnect");
    }

    #[test]
    fn sanitizes_ansi_and_control_characters() {
        assert_eq!(
            sanitize_telemetry_label("\u{1b}[1mclaude-opus-4-6\u{1b}[0m\n"),
            "claude-opus-4-6"
        );
    }

    #[test]
    fn project_profile_tracks_languages_and_mixed_state() {
        let mut profile = TelemetryProjectProfile::default();
        profile.note_extension("rs");
        assert!(!profile.mixed());
        profile.note_extension("ts");
        assert!(profile.mixed());
        profile.note_extension("lock");
        assert!(profile.lang_rust);
        assert!(profile.lang_js_ts);
    }

    #[test]
    fn sanitizes_feedback_text() {
        let raw = format!("  ok\u{0000}\n{}  ", "x".repeat(2100));
        let sanitized = sanitize_feedback_text(&raw);
        assert!(sanitized.starts_with("ok\n"));
        assert_eq!(sanitized.chars().count(), 2000);
        assert!(!sanitized.contains('\u{0000}'));
    }

    #[test]
    fn detects_test_runs_from_tool_input() {
        assert!(looks_like_telemetry_test_run(
            "bash",
            &serde_json::json!({ "command": "cargo test -p jcode" })
        ));
        assert!(looks_like_telemetry_test_run(
            "schedule",
            &serde_json::json!({ "task": "run pytest overnight" })
        ));
        assert!(!looks_like_telemetry_test_run(
            "bash",
            &serde_json::json!({ "command": "cargo build" })
        ));
    }

    #[test]
    fn extracts_mcp_server_names() {
        assert_eq!(
            mcp_telemetry_server_name("mcp__github__issue", &serde_json::Value::Null).as_deref(),
            Some("github")
        );
        assert_eq!(
            mcp_telemetry_server_name(
                "mcp",
                &serde_json::json!({ "server": "\u{1b}[1mlinear\u{1b}[0m" })
            )
            .as_deref(),
            Some("linear")
        );
    }
}
