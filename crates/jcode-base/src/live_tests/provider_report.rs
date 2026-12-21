// Purpose: Resolve provider aliases, merge matching ledger evidence and label its age and build source.
// Invariants: Report absent evidence separately from failure and show merged verdicts for the selected provider and model.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/strict_report.rs
// └── crates/jcode-base/src/live_tests/tests.rs
use super::strict::{latest_coverage_entries_by_provider_model_test, merge_checkpoint_status};
use super::*;
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::path::Path;

pub fn format_provider_test_coverage_report(
    provider_query: &str,
    model_query: &str,
    coverage_path: Option<&Path>,
) -> String {
    let mut out = String::new();
    out.push_str("# Provider test coverage\n\n");
    out.push_str("Developer/live verification evidence recorded by jcode. This is evidence, not a guarantee of future provider availability.\n\n");
    out.push_str(&format!("Provider: {}\n", provider_query));
    out.push_str(&format!("Model: {}\n\n", model_query));

    let (coverage, path) = match load_coverage(coverage_path) {
        Ok(loaded) => loaded,
        Err(err) => {
            out.push_str("Status: No verification ledger found on this install\n\n");
            out.push_str("No local or bundled developer live-test coverage file could be loaded. ");
            out.push_str("Once jcode ships a curated developer coverage snapshot, this command should prefer that snapshot and separately show local evidence.\n\n");
            out.push_str(&format!("Ledger error: {}\n\n", err));
            out.push_str("You can generate local evidence with:\n\n");
            out.push_str(&format!(
                "  jcode auth-test --provider {} --model {}",
                provider_query, model_query
            ));
            return out;
        }
    };

    let provider_norm = normalize_provider_test_coverage_key(provider_query);
    let provider_aliases = provider_test_coverage_lookup_aliases(&provider_norm);
    let model_norm = normalize_provider_test_coverage_key(model_query);
    let mut matches = coverage
        .latest
        .iter()
        .filter(|(_, entry)| {
            let entry_provider = normalize_provider_test_coverage_key(&entry.provider_id);
            let entry_label = normalize_provider_test_coverage_key(&entry.provider_label);
            let entry_model = entry
                .model
                .as_deref()
                .map(normalize_provider_test_coverage_key)
                .unwrap_or_else(|| "*".to_string());
            (provider_aliases.contains(&entry_provider) || provider_aliases.contains(&entry_label))
                && (entry_model == model_norm || model_norm == "*")
        })
        .collect::<Vec<_>>();
    // Spend uses the same snapshot as the strict report. A newer offline run
    // can be the latest verdict without erasing an observed paid response.
    let spend_entries = latest_coverage_entries_by_provider_model_test(matches.iter().copied());
    let recorded_spend = LiveCoverageRecordedSpend::from_entries(spend_entries.into_values());
    matches.sort_by_key(|(_, entry)| entry.recorded_at);
    let mut latest_by_target = BTreeMap::new();
    for (_, entry) in matches {
        let key = (
            normalize_provider_test_coverage_key(&entry.provider_id),
            entry
                .model
                .as_deref()
                .map(normalize_provider_test_coverage_key)
                .unwrap_or_else(|| "*".to_string()),
            entry.test_name.clone(),
        );
        latest_by_target.insert(key, entry);
    }
    let mut matches = latest_by_target.into_values().collect::<Vec<_>>();
    matches.sort_by_key(|entry| entry.recorded_at);

    let Some(entry) = matches.last() else {
        out.push_str("Status: Not yet covered by this jcode verification ledger\n\n");
        out.push_str(&format!("Ledger: {}\n\n", path.display()));
        out.push_str("This does not mean the provider/model is broken. It only means jcode has no recorded live verification evidence for this exact provider/model pair.\n");
        return out;
    };

    let mut expected_checkpoints = Vec::new();
    let mut checkpoint_statuses = BTreeMap::new();
    for matched in &matches {
        for checkpoint in &matched.expected_checkpoints {
            if !expected_checkpoints.contains(checkpoint) {
                expected_checkpoints.push(checkpoint.clone());
            }
        }
        for (checkpoint, status) in &matched.checkpoint_statuses {
            let merged = merge_checkpoint_status(checkpoint_statuses.get(checkpoint), status);
            checkpoint_statuses.insert(checkpoint.clone(), merged);
        }
    }

    let passed = checkpoint_statuses
        .values()
        .filter(|status| matches!(status, LiveVerificationStageStatus::Passed))
        .count();
    let total = checkpoint_statuses.len().max(expected_checkpoints.len());
    let all_expected_passed = expected_checkpoints.iter().all(|checkpoint| {
        matches!(
            checkpoint_statuses.get(checkpoint),
            Some(LiveVerificationStageStatus::Passed)
        )
    });
    let status = if all_expected_passed && total > 0 {
        "Fully tested"
    } else if passed > 0 {
        "Partially tested"
    } else {
        "Tested, but no passing checkpoints recorded"
    };

    out.push_str(&format!("Status: {}\n", status));
    out.push_str(&format!(
        "Last tested: {} by {}\n",
        humanize_time_ago(entry.recorded_at, Utc::now()),
        coverage_actor_label(entry.jcode_git_dirty, &entry.jcode_version),
    ));
    out.push_str(&format!("Evidence source: {}\n", path.display()));
    out.push_str(&format!("Matching evidence entries: {}\n", matches.len()));
    out.push_str(&format!("Test name: {}\n", entry.test_name));
    out.push_str(&format!(
        "Tested with: jcode {} ({}){}\n\n",
        entry.jcode_version,
        entry.jcode_git_hash,
        if entry.jcode_git_dirty { ", dirty" } else { "" }
    ));

    recorded_spend.append_report(&mut out);
    out.push_str("## Checkpoints\n\n");
    for checkpoint in &expected_checkpoints {
        let status = checkpoint_statuses
            .get(checkpoint)
            .cloned()
            .unwrap_or(LiveVerificationStageStatus::NotRun);
        out.push_str(&format!(
            "{} {} - {:?}\n",
            provider_test_coverage_icon(&status),
            provider_test_coverage_checkpoint_label(checkpoint),
            status
        ));
    }

    let readiness_gaps = expected_checkpoints
        .iter()
        .filter(|checkpoint| {
            !matches!(
                checkpoint_statuses.get(*checkpoint),
                Some(LiveVerificationStageStatus::Passed)
            )
        })
        .cloned()
        .collect::<Vec<_>>();
    if !readiness_gaps.is_empty() {
        out.push_str("\n## Readiness gaps\n\n");
        for gap in &readiness_gaps {
            out.push_str(&format!("- {}\n", gap));
        }
    }

    out.push_str("\n## What this means\n\n");
    out.push_str("These checks exercise real jcode runtime paths, including basic chat and tool-use smoke tests when present. Missing evidence should be read as 'not yet recorded', not as a failure.\n");
    out
}

fn normalize_provider_test_coverage_key(value: &str) -> String {
    value.trim().to_ascii_lowercase().replace(['_', ' '], "-")
}

fn provider_test_coverage_lookup_aliases(provider_norm: &str) -> Vec<String> {
    let mut aliases = vec![provider_norm.to_string()];
    match provider_norm {
        "opencode" => aliases.push("opencode-zen".to_string()),
        "opencode-zen" => aliases.push("opencode".to_string()),
        _ => {}
    }
    aliases
}

fn provider_test_coverage_icon(status: &LiveVerificationStageStatus) -> &'static str {
    match status {
        LiveVerificationStageStatus::Passed => "✓",
        LiveVerificationStageStatus::Failed => "✗",
        LiveVerificationStageStatus::Blocked => "!",
        LiveVerificationStageStatus::Skipped => "-",
        LiveVerificationStageStatus::NotRun => "•",
    }
}

fn provider_test_coverage_checkpoint_label(checkpoint: &str) -> String {
    match checkpoint {
        checkpoints::AUTH_CREDENTIAL_LOADED => "Credential loaded".to_string(),
        checkpoints::NON_STREAMING_CHAT_COMPLETION => "Basic chat completion".to_string(),
        checkpoints::TOOL_CALL_PARSE => "Tool call parsed".to_string(),
        checkpoints::TOOL_EXECUTION_LOOP => "Tool execution loop".to_string(),
        checkpoints::TOOL_RESULT_FOLLOWUP => "Tool result follow-up".to_string(),
        checkpoints::REAL_JCODE_TOOL_SMOKE => "Real jcode tool smoke".to_string(),
        other => other.replace('_', " "),
    }
}

/// Render a UTC instant as a compact, human "how long ago" string plus the
/// absolute date, e.g. "3 days ago (2026-05-27)". `now` is passed in so the
/// output is deterministic in tests.
pub(super) fn humanize_time_ago(when: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let delta = now.signed_duration_since(when);
    let date = when.format("%Y-%m-%d").to_string();
    if delta.num_seconds() < 0 {
        // Clock skew / future timestamp: don't claim a negative age.
        return format!("just now ({date})");
    }
    let secs = delta.num_seconds();
    let rel = if secs < 60 {
        "just now".to_string()
    } else if delta.num_minutes() < 60 {
        let m = delta.num_minutes();
        format!("{m} minute{} ago", if m == 1 { "" } else { "s" })
    } else if delta.num_hours() < 24 {
        let h = delta.num_hours();
        format!("{h} hour{} ago", if h == 1 { "" } else { "s" })
    } else if delta.num_days() < 30 {
        let d = delta.num_days();
        format!("{d} day{} ago", if d == 1 { "" } else { "s" })
    } else if delta.num_days() < 365 {
        let mo = delta.num_days() / 30;
        format!("{mo} month{} ago", if mo == 1 { "" } else { "s" })
    } else {
        let y = delta.num_days() / 365;
        format!("{y} year{} ago", if y == 1 { "" } else { "s" })
    };
    format!("{rel} ({date})")
}

/// Who last exercised this pair: a clean release build is treated as a real
/// user's run, a dirty/dev build is a developer testing locally. This is a
/// durable, evidence-based classification (the build flag is recorded per run).
pub(super) fn coverage_actor_label(dirty: bool, version: &str) -> &'static str {
    let v = version.to_ascii_lowercase();
    if dirty || v.contains("dirty") || v.contains("-dev") || v.contains("dev (") {
        "developer (dev build)"
    } else {
        "user (release build)"
    }
}
