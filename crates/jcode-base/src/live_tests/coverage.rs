// Purpose: Represent exact model results, provider summaries, issue targets, monitor rows and recorded spend.
// Invariants: Distinguish absent checkpoints from nonpassing verdicts and leave missing reported costs unset.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests/issues.rs
// ├── crates/jcode-base/src/live_tests/roster.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// └── crates/jcode-base/src/live_tests/strict_report.rs
use super::LiveVerificationStageStatus;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveCoverageCheckpointDefinition {
    pub id: String,
    pub label: String,
    pub category: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveProviderModelCoveragePair {
    pub provider_id: String,
    pub provider_label: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_provider_ids: Vec<String>,
    pub covered: bool,
    pub latest_recorded_at: DateTime<Utc>,
    /// jcode version string that produced the most recent entry for this pair.
    #[serde(default)]
    pub latest_jcode_version: String,
    /// Whether the most recent run came from a dirty (dev) build. Used to label
    /// the run as developer-driven vs user-driven (clean release build).
    #[serde(default)]
    pub latest_jcode_dirty: bool,
    pub entries: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed_checkpoints: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_checkpoints: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub non_passing_checkpoints: BTreeMap<String, LiveVerificationStageStatus>,
}

impl LiveProviderModelCoveragePair {
    pub(super) fn checkpoint_status(
        &self,
        checkpoint: &str,
    ) -> Option<LiveVerificationStageStatus> {
        if self
            .passed_checkpoints
            .iter()
            .any(|passed| passed == checkpoint)
        {
            return Some(LiveVerificationStageStatus::Passed);
        }
        // Checkpoints listed in `missing_checkpoints` (and anything else
        // unknown) intentionally fall through to `None`.
        self.non_passing_checkpoints.get(checkpoint).copied()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveProviderCoverageSummary {
    pub provider_id: String,
    pub provider_label: String,
    pub total_model_pairs: usize,
    pub covered_model_pairs: usize,
    pub coverage_percent: f64,
    #[serde(default)]
    pub basic_chat_passed_model_pairs: usize,
    #[serde(default)]
    pub tool_smoke_passed_model_pairs: usize,
    #[serde(default)]
    pub tool_smoke_skipped_model_pairs: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models_without_strict_coverage: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct IssueDrivenLiveProviderTargetSummary {
    pub provider_id: String,
    pub provider_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub status: String,
    pub reason: String,
    pub issue_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observed_models: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covered_models: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub missing_checkpoints_by_model: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveProviderModelCoverageSummary {
    pub schema_version: u32,
    pub generated_at: DateTime<Utc>,
    pub coverage_source: String,
    pub denominator: String,
    pub covered_definition: String,
    pub total_provider_model_pairs: usize,
    pub covered_provider_model_pairs: usize,
    pub coverage_percent: f64,
    pub required_checkpoints: Vec<LiveCoverageCheckpointDefinition>,
    pub providers: Vec<LiveProviderCoverageSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncovered_pairs: Vec<LiveProviderModelCoveragePair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covered_pairs: Vec<LiveProviderModelCoveragePair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_only_entries: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_provider_ids_without_live_model_coverage: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issue_driven_targets: Vec<IssueDrivenLiveProviderTargetSummary>,
    /// Cumulative token/cost spend recorded across all billable runs in the
    /// ledger (e.g. provider-doctor full-tier runs).
    #[serde(default)]
    pub recorded_spend: LiveCoverageRecordedSpend,
    /// Full monitoring roster: every provider jcode knows about (OpenAI-compatible
    /// profiles + login providers), whether `provider-doctor` can drive it, whether
    /// a credential is present, and how much live READY evidence exists. Lets the
    /// report enumerate *every* provider, not just ones with ledger evidence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_roster: Vec<ProviderMonitorEntry>,
}

/// One row in the full provider-monitoring roster.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderMonitorEntry {
    pub provider_id: String,
    pub display_name: String,
    /// Human label for how this provider authenticates (e.g. "OAuth",
    /// "API key"). Lets the roster disambiguate sibling providers that share a
    /// backend but differ by credential path -- e.g. `claude` (OAuth /
    /// subscription) vs `anthropic-api` (direct API key).
    #[serde(default)]
    pub auth_method: String,
    /// True when `jcode provider-doctor <id>` can drive this provider today
    /// (OpenAI-compatible profile exists for the id).
    pub doctor_drivable: bool,
    /// True when an API key is present in env or the provider's `.env` file.
    pub has_credential: bool,
    /// Number of provider/model pairs that reached READY (strict-covered).
    pub ready_pairs: usize,
    /// Number of provider/model pairs observed in the ledger (any evidence).
    pub observed_pairs: usize,
    /// Coarse status string for at-a-glance scanning.
    pub status: String,
}

/// Cumulative spend aggregated from per-run `spend` metadata in the ledger.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveCoverageRecordedSpend {
    /// Number of ledger entries that carried spend data.
    pub runs_with_spend: usize,
    pub billable_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    /// Sum of provider-reported costs (USD), when any run reported one.
    pub reported_cost_usd: Option<f64>,
}

impl LiveCoverageRecordedSpend {
    pub(super) fn accumulate(&mut self, spend: &Value) {
        self.runs_with_spend += 1;
        let read = |key: &str| spend.get(key).and_then(Value::as_u64).unwrap_or(0);
        self.billable_calls += read("billable_calls");
        self.prompt_tokens += read("prompt_tokens");
        self.completion_tokens += read("completion_tokens");
        self.total_tokens += read("total_tokens");
        if let Some(cost) = spend.get("reported_cost_usd").and_then(Value::as_f64) {
            *self.reported_cost_usd.get_or_insert(0.0) += cost;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.runs_with_spend == 0
    }
}
