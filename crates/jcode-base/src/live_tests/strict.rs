// Purpose: Deduplicate runs and aggregate strict checkpoint coverage, spend and issue evidence by exact provider and model.
// Invariants: Exclude provider-only rows from pair totals and retain distinct verdicts so skipped runs cannot erase passes.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/issues.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/roster.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// └── crates/jcode-base/src/live_tests/provider_report.rs
use super::issues::issue_driven_target_summaries;
use super::roster::{
    build_provider_roster, canonical_live_provider_identity, known_live_model_provider_ids,
};
use super::*;
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};

/// Stable lowercase token for a checkpoint verdict, used to build the dedup
/// signature so two runs recording the same checkpoint ids with different
/// verdicts hash distinctly. Mirrors the serde representation but is computed
/// directly so it never depends on `Serialize` formatting.
fn checkpoint_status_token(status: &LiveVerificationStageStatus) -> &'static str {
    match status {
        LiveVerificationStageStatus::Passed => "passed",
        LiveVerificationStageStatus::Failed => "failed",
        LiveVerificationStageStatus::Blocked => "blocked",
        LiveVerificationStageStatus::Skipped => "skipped",
        LiveVerificationStageStatus::NotRun => "notrun",
    }
}

#[derive(Default)]
struct ProviderModelCoverageBuilder {
    provider_id: String,
    provider_label: String,
    model: String,
    latest_recorded_at: Option<DateTime<Utc>>,
    latest_jcode_version: String,
    latest_jcode_dirty: bool,
    entries: usize,
    capabilities: BTreeSet<String>,
    source_provider_ids: BTreeSet<String>,
    checkpoint_statuses: BTreeMap<String, LiveVerificationStageStatus>,
}

impl ProviderModelCoverageBuilder {
    fn record(&mut self, entry: &LiveVerificationCoverageEntry) {
        self.entries += 1;
        if self.provider_id.is_empty() {
            self.provider_id = entry.provider_id.clone();
        }
        if self.provider_label.is_empty() {
            self.provider_label = entry.provider_label.clone();
        }
        if self.model.is_empty() {
            self.model = entry.model.clone().unwrap_or_else(|| "*".to_string());
        }
        self.source_provider_ids.insert(entry.provider_id.clone());
        if self
            .latest_recorded_at
            .map(|latest| entry.recorded_at > latest)
            .unwrap_or(true)
        {
            self.latest_recorded_at = Some(entry.recorded_at);
            self.latest_jcode_version = entry.jcode_version.clone();
            self.latest_jcode_dirty = entry.jcode_git_dirty;
        }
        self.capabilities.extend(entry.capabilities.iter().cloned());
        for (checkpoint, status) in &entry.checkpoint_statuses {
            let merged = merge_checkpoint_status(self.checkpoint_statuses.get(checkpoint), status);
            self.checkpoint_statuses.insert(checkpoint.clone(), merged);
        }
    }

    fn finish(self) -> LiveProviderModelCoveragePair {
        let mut passed_checkpoints = Vec::new();
        let mut missing_checkpoints = Vec::new();
        let mut non_passing_checkpoints = BTreeMap::new();

        for checkpoint in STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS {
            match self.checkpoint_statuses.get(*checkpoint) {
                Some(LiveVerificationStageStatus::Passed) => {
                    passed_checkpoints.push((*checkpoint).to_string());
                }
                Some(status) => {
                    non_passing_checkpoints.insert((*checkpoint).to_string(), *status);
                }
                None => missing_checkpoints.push((*checkpoint).to_string()),
            }
        }

        let covered = missing_checkpoints.is_empty() && non_passing_checkpoints.is_empty();
        LiveProviderModelCoveragePair {
            provider_id: self.provider_id,
            provider_label: self.provider_label,
            model: self.model,
            source_provider_ids: self.source_provider_ids.into_iter().collect(),
            covered,
            latest_recorded_at: self.latest_recorded_at.unwrap_or_else(Utc::now),
            latest_jcode_version: self.latest_jcode_version,
            latest_jcode_dirty: self.latest_jcode_dirty,
            entries: self.entries,
            capabilities: self.capabilities.into_iter().collect(),
            passed_checkpoints,
            missing_checkpoints,
            non_passing_checkpoints,
        }
    }
}

pub(super) fn merge_checkpoint_status(
    current: Option<&LiveVerificationStageStatus>,
    incoming: &LiveVerificationStageStatus,
) -> LiveVerificationStageStatus {
    use LiveVerificationStageStatus::{Blocked, Failed, NotRun, Passed, Skipped};

    fn rank(status: &LiveVerificationStageStatus) -> u8 {
        match status {
            Passed => 5,
            Failed => 4,
            Blocked => 3,
            Skipped => 2,
            NotRun => 1,
        }
    }

    match current {
        Some(existing) if rank(existing) >= rank(incoming) => *existing,
        _ => *incoming,
    }
}

pub fn strict_live_provider_model_coverage_summary(
    coverage: &LiveVerificationCoverage,
    coverage_source: impl Into<String>,
) -> LiveProviderModelCoverageSummary {
    let mut summary = summarize_coverage_snapshot(coverage, coverage_source);
    summary.provider_roster = build_provider_roster(&summary.providers);
    summary
}

/// Summarize recorded evidence independently of this install's credentials.
pub(super) fn summarize_coverage_snapshot(
    coverage: &LiveVerificationCoverage,
    coverage_source: impl Into<String>,
) -> LiveProviderModelCoverageSummary {
    let mut builders: BTreeMap<(String, String), ProviderModelCoverageBuilder> = BTreeMap::new();
    let mut provider_only_entries = BTreeSet::new();
    let latest_entries = latest_coverage_entries_by_provider_model_test(&coverage.latest);
    let recorded_spend = LiveCoverageRecordedSpend::from_entries(latest_entries.values().copied());

    for (key, entry) in latest_entries {
        let model = entry.model.as_deref().map(str::trim).unwrap_or("*");
        if model.is_empty() || model == "*" {
            provider_only_entries.insert(key.clone());
            continue;
        }
        let provider_identity =
            canonical_live_provider_identity(&entry.provider_id, &entry.provider_label);
        builders
            .entry((provider_identity.0.clone(), model.to_string()))
            .or_insert_with(|| ProviderModelCoverageBuilder {
                provider_id: provider_identity.0.clone(),
                provider_label: provider_identity.1.clone(),
                model: model.to_string(),
                ..ProviderModelCoverageBuilder::default()
            })
            .record(entry);
    }

    let mut covered_pairs = Vec::new();
    let mut uncovered_pairs = Vec::new();
    let mut provider_labels = BTreeMap::new();
    /// Per-provider rollup accumulated while folding coverage pairs:
    /// (total pairs, covered pairs, models missing strict coverage,
    /// basic-chat passes, tool-smoke passes, tool-smoke skips).
    type ProviderTotals = (usize, usize, Vec<String>, usize, usize, usize);
    let mut provider_totals: BTreeMap<String, ProviderTotals> = BTreeMap::new();

    for pair in builders
        .into_values()
        .map(ProviderModelCoverageBuilder::finish)
    {
        provider_labels.insert(pair.provider_id.clone(), pair.provider_label.clone());
        let totals = provider_totals
            .entry(pair.provider_id.clone())
            .or_insert_with(|| (0, 0, Vec::new(), 0, 0, 0));
        totals.0 += 1;
        if matches!(
            pair.checkpoint_status(checkpoints::NON_STREAMING_CHAT_COMPLETION),
            Some(LiveVerificationStageStatus::Passed)
        ) {
            totals.3 += 1;
        }
        match pair.checkpoint_status(checkpoints::REAL_JCODE_TOOL_SMOKE) {
            Some(LiveVerificationStageStatus::Passed) => totals.4 += 1,
            Some(LiveVerificationStageStatus::Skipped) => totals.5 += 1,
            _ => {}
        }
        if pair.covered {
            totals.1 += 1;
            covered_pairs.push(pair);
        } else {
            totals.2.push(pair.model.clone());
            uncovered_pairs.push(pair);
        }
    }

    covered_pairs.sort_by(|a, b| {
        a.provider_id
            .cmp(&b.provider_id)
            .then_with(|| a.model.cmp(&b.model))
    });
    uncovered_pairs.sort_by(|a, b| {
        a.provider_id
            .cmp(&b.provider_id)
            .then_with(|| a.model.cmp(&b.model))
    });

    let providers = provider_totals
        .into_iter()
        .map(
            |(
                provider_id,
                (
                    total,
                    covered,
                    mut models_without_strict_coverage,
                    basic_chat_passed,
                    tool_smoke_passed,
                    tool_smoke_skipped,
                ),
            )| {
                models_without_strict_coverage.sort();
                LiveProviderCoverageSummary {
                    provider_label: provider_labels
                        .get(&provider_id)
                        .cloned()
                        .unwrap_or_else(|| provider_id.clone()),
                    provider_id,
                    total_model_pairs: total,
                    covered_model_pairs: covered,
                    coverage_percent: percent(covered, total),
                    basic_chat_passed_model_pairs: basic_chat_passed,
                    tool_smoke_passed_model_pairs: tool_smoke_passed,
                    tool_smoke_skipped_model_pairs: tool_smoke_skipped,
                    models_without_strict_coverage,
                }
            },
        )
        .collect::<Vec<_>>();

    let observed_providers = providers
        .iter()
        .map(|provider| provider.provider_id.as_str())
        .collect::<BTreeSet<_>>();
    let known_provider_ids_without_live_model_coverage = known_live_model_provider_ids()
        .into_iter()
        .filter(|provider_id| !observed_providers.contains(provider_id.as_str()))
        .collect::<Vec<_>>();

    let total_provider_model_pairs = covered_pairs.len() + uncovered_pairs.len();
    let covered_provider_model_pairs = covered_pairs.len();
    let issue_driven_targets = issue_driven_target_summaries(&covered_pairs, &uncovered_pairs);

    LiveProviderModelCoverageSummary {
        schema_version: SCHEMA_VERSION,
        generated_at: Utc::now(),
        coverage_source: coverage_source.into(),
        denominator: "observed canonical provider/model pairs in the live verification coverage ledger"
            .to_string(),
        covered_definition: "covered means every strict provider/model E2E checkpoint passed for the exact canonical provider id and model after login-provider alias normalization: live catalog, current-session catalog refresh, TUI picker visibility/fallback labeling, model switch route, non-streaming completion, streaming completion, tool-call parse, tool execution loop, tool-result followup, and real Jcode tool smoke".to_string(),
        total_provider_model_pairs,
        covered_provider_model_pairs,
        coverage_percent: percent(covered_provider_model_pairs, total_provider_model_pairs),
        required_checkpoints: strict_required_checkpoint_definitions(),
        providers,
        uncovered_pairs,
        covered_pairs,
        provider_only_entries: provider_only_entries.into_iter().collect(),
        known_provider_ids_without_live_model_coverage,
        issue_driven_targets,
        recorded_spend,
        provider_roster: Vec::new(),
    }
}

pub(super) fn latest_coverage_entries_by_provider_model_test<'a>(
    entries: impl IntoIterator<Item = (&'a String, &'a LiveVerificationCoverageEntry)>,
) -> BTreeMap<String, &'a LiveVerificationCoverageEntry> {
    /// Coverage entries keyed by (provider identity, model, test name,
    /// expected checkpoints), each holding the latest (coverage key, entry).
    type LatestByTarget<'a> = BTreeMap<
        (String, String, String, Vec<String>),
        (&'a String, &'a LiveVerificationCoverageEntry),
    >;
    let mut latest_by_target_and_checkpoints: LatestByTarget = BTreeMap::new();
    for (key, entry) in entries {
        let provider_identity =
            canonical_live_provider_identity(&entry.provider_id, &entry.provider_label);
        let model = entry
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or("*")
            .to_string();
        // Key on the full checkpoint *status* signature, not just the checkpoint
        // names. Two runs of the same command can record the identical set of
        // checkpoint ids with different verdicts -- e.g. a full-tier doctor run
        // that actually exercises chat/streaming/tool stages (Passed) vs a later
        // lighter-tier re-run that records those same stages as Skipped. Keying
        // on names alone would let the newer-but-weaker run evict the older
        // passing run, hiding real READY evidence before the status-aware merge
        // in `ProviderModelCoverageBuilder` ever sees it. Including the verdicts
        // keeps both signatures alive so the merge can promote the best evidence.
        let checkpoint_signature = entry
            .checkpoint_statuses
            .iter()
            .map(|(id, status)| format!("{id}={}", checkpoint_status_token(status)))
            .collect::<Vec<_>>();
        let target_key = (
            provider_identity.0,
            model,
            entry.test_name.clone(),
            checkpoint_signature,
        );
        let replace = latest_by_target_and_checkpoints
            .get(&target_key)
            .map(|(_, current)| entry.recorded_at > current.recorded_at)
            .unwrap_or(true);
        if replace {
            latest_by_target_and_checkpoints.insert(target_key, (key, entry));
        }
    }
    latest_by_target_and_checkpoints
        .into_values()
        .map(|(key, entry)| (key.clone(), entry))
        .collect()
}

fn percent(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        ((numerator as f64 / denominator as f64) * 10_000.0).round() / 100.0
    }
}

fn strict_required_checkpoint_definitions() -> Vec<LiveCoverageCheckpointDefinition> {
    STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS
        .iter()
        .map(|id| {
            let definition = END_TO_END_CHECKPOINTS
                .iter()
                .find(|definition| definition.id == *id)
                .expect("strict coverage checkpoint should exist in taxonomy");
            LiveCoverageCheckpointDefinition {
                id: definition.id.to_string(),
                label: definition.label.to_string(),
                category: definition.category.to_string(),
            }
        })
        .collect()
}
