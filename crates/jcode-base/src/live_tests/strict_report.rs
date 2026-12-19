// Purpose: Render staged provider progress, blockers, suggested checks, issue gaps and the monitor roster.
// Invariants: Keep pipeline order and apply display limits without changing totals or recorded results.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/strict_report.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests/roster.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/strict_report.rs
// ├── crates/jcode-base/src/live_tests.rs
// └── crates/jcode-base/src/live_tests/coverage_tests.rs
use super::provider_report::{coverage_actor_label, humanize_time_ago};
use super::roster::doctor_supports_provider;
use super::*;
use chrono::Utc;

/// Short, human label for each strict checkpoint, in pipeline order. Used to
/// render the per-pair progress bar and to name the first blocker in English.
const STRICT_PIPELINE_STAGES: &[(&str, &str)] = &[
    (checkpoints::MODEL_CATALOG_LIVE_ENDPOINT, "live catalog"),
    (
        checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
        "catalog reload",
    ),
    (checkpoints::PICKER_LIVE_MODELS, "picker shows model"),
    (checkpoints::PICKER_FALLBACK_LABELING, "picker labeling"),
    (checkpoints::MODEL_SWITCH_ROUTE, "model switch"),
    (checkpoints::NON_STREAMING_CHAT_COMPLETION, "chat reply"),
    (checkpoints::STREAMING_CHAT_COMPLETION, "streaming reply"),
    (checkpoints::TOOL_CALL_PARSE, "tool-call parse"),
    (checkpoints::TOOL_EXECUTION_LOOP, "tool execution"),
    (checkpoints::TOOL_RESULT_FOLLOWUP, "tool-result followup"),
    (checkpoints::REAL_JCODE_TOOL_SMOKE, "real tool smoke"),
];

/// Plain-English description of the first thing standing between a pair and
/// READY, plus whether it is a hard failure (ran and failed/blocked) or just
/// "never run". Returns `None` when every stage passed.
fn first_blocker(
    pair: &LiveProviderModelCoveragePair,
) -> Option<(&'static str, &'static str, bool)> {
    for (id, label) in STRICT_PIPELINE_STAGES {
        match pair.checkpoint_status(id) {
            Some(LiveVerificationStageStatus::Passed) => continue,
            Some(LiveVerificationStageStatus::Skipped) => continue,
            Some(LiveVerificationStageStatus::Failed)
            | Some(LiveVerificationStageStatus::Blocked) => return Some((id, label, true)),
            Some(LiveVerificationStageStatus::NotRun) | None => return Some((id, label, false)),
        }
    }
    None
}

/// Suggest the `provider-doctor` tier that would next exercise the given stage,
/// so the reader knows exactly which command to run to make progress.
fn doctor_tier_for_stage(stage_id: &str) -> &'static str {
    match stage_id {
        checkpoints::NON_STREAMING_CHAT_COMPLETION
        | checkpoints::STREAMING_CHAT_COMPLETION
        | checkpoints::TOOL_CALL_PARSE
        | checkpoints::TOOL_EXECUTION_LOOP
        | checkpoints::TOOL_RESULT_FOLLOWUP
        | checkpoints::REAL_JCODE_TOOL_SMOKE => "full",
        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT => "catalog",
        _ => "offline",
    }
}

pub fn format_strict_live_provider_model_coverage_summary(
    summary: &LiveProviderModelCoverageSummary,
    gap_limit: usize,
) -> String {
    let mut out = String::new();
    let stage_count = STRICT_PIPELINE_STAGES.len();
    let now = Utc::now();
    out.push_str("Live provider/model readiness\n");
    out.push_str("=============================\n\n");

    // -- Headline: the one number that matters. --------------------------------
    out.push_str(&format!(
        "READY: {}/{} provider+model pairs ({:.0}%) passed the full {}-stage pipeline.\n",
        summary.covered_provider_model_pairs,
        summary.total_provider_model_pairs,
        summary.coverage_percent,
        stage_count,
    ));
    out.push_str("A pair is READY only after every stage below passes in a real Jcode runtime.\n");
    out.push_str("Anything short of READY is work-in-progress, not necessarily broken -- the\n");
    out.push_str("list below shows exactly how far each pair got and what to run next.\n\n");

    // -- The pipeline legend (the 11 stages, numbered, in order). --------------
    out.push_str(&format!(
        "The pipeline ({stage_count} stages, in order; a pair is READY only after the last):\n"
    ));
    for (index, (_, label)) in STRICT_PIPELINE_STAGES.iter().enumerate() {
        out.push_str(&format!("  {:>2}. {}\n", index + 1, label));
    }
    out.push('\n');

    // -- Per-provider rollup. --------------------------------------------------
    let all_pairs_for_rollup = summary
        .covered_pairs
        .iter()
        .chain(summary.uncovered_pairs.iter())
        .collect::<Vec<_>>();
    out.push_str(
        "Per provider (ready pairs / pairs seen, and the closest pair still in progress):\n",
    );
    out.push_str(&format!(
        "  {:<22} {:>9}   closest pair still in progress\n",
        "provider", "ready/seen"
    ));
    out.push_str("  ----------------------------------------------------------------\n");
    if summary.providers.is_empty() {
        out.push_str("  (no provider has model-specific live evidence yet)\n");
    } else {
        for provider in &summary.providers {
            let not_ready = provider
                .total_model_pairs
                .saturating_sub(provider.covered_model_pairs);
            let detail = if not_ready == 0 && provider.total_model_pairs > 0 {
                "all seen pairs READY".to_string()
            } else {
                // The not-yet-READY pair that climbed furthest, plus its blocker.
                let closest = all_pairs_for_rollup
                    .iter()
                    .filter(|pair| pair.provider_id == provider.provider_id && !pair.covered)
                    .max_by_key(|pair| stages_passed(pair));
                match closest {
                    Some(pair) => {
                        let reached = stages_passed(pair);
                        match first_blocker(pair) {
                            Some((_, label, hard_fail)) => {
                                let verb = if hard_fail {
                                    "failed at"
                                } else {
                                    "stuck before"
                                };
                                format!(
                                    "{not_ready} not ready (best {reached}/{stage_count}, {verb} {label})"
                                )
                            }
                            // No hard blocker but still not strictly covered: every
                            // stage was reached, but some were skipped not passed.
                            None => format!(
                                "{not_ready} not ready (best {reached}/{stage_count}, some stages skipped)"
                            ),
                        }
                    }
                    None => format!("{not_ready} not ready"),
                }
            };
            out.push_str(&format!(
                "  {:<22} {:>4}/{:<4}  {}\n",
                provider.provider_id,
                provider.covered_model_pairs,
                provider.total_model_pairs,
                detail,
            ));
        }
    }
    out.push('\n');

    // -- Per-pair list: one line per pair, furthest first. ---------------------
    let mut all_pairs = summary
        .covered_pairs
        .iter()
        .chain(summary.uncovered_pairs.iter())
        .collect::<Vec<_>>();
    // READY pairs first, then by furthest-reached descending, then name.
    all_pairs.sort_by(|a, b| {
        b.covered
            .cmp(&a.covered)
            .then_with(|| stages_passed(b).cmp(&stages_passed(a)))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
            .then_with(|| a.model.cmp(&b.model))
    });

    if all_pairs.is_empty() {
        out.push_str("No provider+model pairs have live evidence yet. Run\n");
        out.push_str("`jcode provider-doctor <provider> --tier full` to record one.\n\n");
    } else {
        // `gap_limit == 0` means "no cap": show every pair.
        let cap = if gap_limit == 0 {
            all_pairs.len()
        } else {
            gap_limit
        };
        let shown = all_pairs.len().min(cap);
        if shown == all_pairs.len() {
            out.push_str(&format!(
                "Each pair, furthest first (all {} shown), one line each:\n",
                all_pairs.len()
            ));
        } else {
            out.push_str(&format!(
                "Each pair, furthest first (showing {shown} of {}), one line each:\n",
                all_pairs.len()
            ));
        }
        let shown_pairs = all_pairs.iter().take(cap).collect::<Vec<_>>();
        // Pad the status and name columns so the per-pair detail stays aligned.
        let status_width = shown_pairs
            .iter()
            .map(|pair| pair_status_token(pair, stage_count).len())
            .max()
            .unwrap_or(5)
            .max(5);
        let name_width = shown_pairs
            .iter()
            .map(|pair| pair.provider_id.len() + 3 + pair.model.len())
            .max()
            .unwrap_or(0);
        for pair in &shown_pairs {
            let status = pair_status_token(pair, stage_count);
            let name = format!("{} / {}", pair.provider_id, pair.model);
            let tested = format!(
                "last tested {} by {}",
                humanize_time_ago(pair.latest_recorded_at, now),
                coverage_actor_label(pair.latest_jcode_dirty, &pair.latest_jcode_version),
            );
            let detail = if pair.covered {
                tested
            } else {
                match first_blocker(pair) {
                    Some((stage_id, label, hard_fail)) => {
                        let verb = if hard_fail {
                            "failed at"
                        } else {
                            "stuck before"
                        };
                        let fix = pair_fix_hint(&pair.provider_id, &pair.model, stage_id);
                        format!("{verb} `{label}`; {fix}; {tested}")
                    }
                    None => tested,
                }
            };
            out.push_str(&format!(
                "  {status:<status_width$}  {name:<name_width$}  {detail}\n"
            ));
        }
        out.push('\n');
    }

    // -- Full provider monitoring roster: EVERY provider jcode knows about. ----
    if !summary.provider_roster.is_empty() {
        let roster = &summary.provider_roster;
        let ready = roster.iter().filter(|e| e.status == "READY").count();
        out.push_str(&format!(
            "Provider monitor ({} providers; {} READY):\n",
            roster.len(),
            ready
        ));
        // Stable, scannable order: READY first, then in progress, then the rest;
        // alphabetical within each bucket.
        fn status_rank(status: &str) -> u8 {
            match status {
                "READY" => 0,
                "in progress" => 1,
                "untested" => 2,
                "no key" => 3,
                "needs native suite" => 4,
                _ => 5,
            }
        }
        let mut rows: Vec<&ProviderMonitorEntry> = roster.iter().collect();
        rows.sort_by(|a, b| {
            status_rank(&a.status)
                .cmp(&status_rank(&b.status))
                .then_with(|| a.provider_id.cmp(&b.provider_id))
        });
        let id_width = rows
            .iter()
            .map(|e| e.provider_id.len())
            .max()
            .unwrap_or(8)
            .max(8);
        let auth_width = rows
            .iter()
            .map(|e| e.auth_method.len())
            .max()
            .unwrap_or(4)
            .max(4);
        out.push_str(&format!(
            "  {:<id_width$}  {:<auth_width$}  {:<18}  {:<7}  {:<4}  {}\n",
            "provider",
            "auth",
            "status",
            "doctor",
            "key",
            "ready/seen pairs",
            id_width = id_width,
            auth_width = auth_width,
        ));
        for entry in rows {
            let doctor = if entry.doctor_drivable { "yes" } else { "no" };
            let key = if entry.has_credential { "yes" } else { "-" };
            let auth = if entry.auth_method.is_empty() {
                "-"
            } else {
                entry.auth_method.as_str()
            };
            out.push_str(&format!(
                "  {:<id_width$}  {:<auth_width$}  {:<18}  {:<7}  {:<4}  {}/{}\n",
                entry.provider_id,
                auth,
                entry.status,
                doctor,
                key,
                entry.ready_pairs,
                entry.observed_pairs,
                id_width = id_width,
                auth_width = auth_width,
            ));
        }
        out.push_str(
            "  Legend: auth=credential path (OAuth/subscription vs direct API key, etc.);\n  \
             doctor=`provider-doctor` can drive it; key=credential present;\n  \
             ready/seen pairs = READY pairs / pairs seen in the ledger (e.g. 1/3 = 1 of 3 ready).\n\n",
        );
    }

    // -- Issue-driven targets (kept, but tightened to one line each). ----------
    if !summary.issue_driven_targets.is_empty() {
        out.push_str("Issue-tracked targets:\n");
        for target in &summary.issue_driven_targets {
            let model = target.model.as_deref().unwrap_or("any live model");
            let issues = target.issue_refs.join(", ");
            let plain = match target.status.as_str() {
                "strict_covered" => "READY",
                "observed_missing_strict_checkpoints" => "seen, not yet READY",
                "no_model_specific_live_evidence" => "no evidence yet",
                other => other,
            };
            out.push_str(&format!(
                "  [{}] {} / {}: {}\n",
                issues, target.provider_id, model, plain
            ));
        }
        out.push('\n');
    }

    // -- Recorded spend so far. ------------------------------------------------
    if !summary.recorded_spend.is_empty() {
        let spend = &summary.recorded_spend;
        out.push_str("Recorded spend (from billable full-tier runs in this ledger):\n");
        out.push_str(&format!(
            "  {} run(s), {} billable API call(s), {} tokens ({} in + {} out)\n",
            spend.runs_with_spend,
            spend.billable_calls,
            spend.total_tokens,
            spend.prompt_tokens,
            spend.completion_tokens,
        ));
        match spend.reported_cost_usd {
            Some(cost) => out.push_str(&format!(
                "  provider-reported cost: ${cost:.6} (only some providers report cost)\n\n"
            )),
            None => out.push_str(
                "  no provider reported a dollar cost; estimate from each provider's token pricing\n\n",
            ),
        }
    }

    // -- Footer: how to act on this report. ------------------------------------
    out.push_str("Next steps:\n");
    out.push_str("  Drive any OpenAI-compatible pair through the pipeline (records evidence):\n");
    out.push_str("    jcode provider-doctor <provider> --tier full   # spends balance\n");
    out.push_str(
        "    jcode provider-doctor <provider> --tier offline # wiring only, no key/spend\n",
    );
    out.push_str("  See docs/PROVIDER_DOCTOR.md for the full guide.\n");
    out.push_str(&format!("\nLedger: {}\n", summary.coverage_source));

    out
}

/// Compact, scannable status token for one provider/model pair, shown as the
/// first column of each per-pair line. READY means every stage passed; anything
/// short of that shows how many stages were cleared, e.g. `6/11`.
fn pair_status_token(pair: &LiveProviderModelCoveragePair, stage_count: usize) -> String {
    if pair.covered {
        "READY".to_string()
    } else {
        format!("{}/{}", stages_passed(pair), stage_count)
    }
}

/// Number of consecutive leading stages a pair has passed (its furthest point in
/// the pipeline), counting passed-or-skipped as cleared.
fn stages_passed(pair: &LiveProviderModelCoveragePair) -> usize {
    let mut passed = 0usize;
    for (id, _) in STRICT_PIPELINE_STAGES {
        match pair.checkpoint_status(id) {
            Some(LiveVerificationStageStatus::Passed)
            | Some(LiveVerificationStageStatus::Skipped) => passed += 1,
            _ => break,
        }
    }
    passed
}

/// The exact command (or guidance) to push a specific pair past its first blocker.
fn pair_fix_hint(provider_id: &str, model: &str, stage_id: &str) -> String {
    if doctor_supports_provider(provider_id) {
        let tier = doctor_tier_for_stage(stage_id);
        format!("run `jcode provider-doctor {provider_id} --model {model} --tier {tier}`")
    } else {
        // opencode and other non-OpenAI-compatible providers are recorded by their
        // own live suites, not provider-doctor.
        format!("re-run the {provider_id} live suite (provider-doctor does not cover it yet)")
    }
}
