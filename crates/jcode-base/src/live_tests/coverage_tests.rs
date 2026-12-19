// Purpose: Construct synthetic coverage entries to exercise verdict merging, issue gaps, report rows and styles.
// Invariants: Require exact model evidence for readiness and preserve passes when subsequent runs skip a stage.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests/strict_report.rs
// ├── crates/jcode-base/src/live_tests/style.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;
use chrono::{Duration, Utc};
use std::collections::BTreeMap;

fn coverage_entry(
    provider_id: &str,
    provider_label: &str,
    model: Option<&str>,
    checkpoint_statuses: BTreeMap<String, LiveVerificationStageStatus>,
) -> LiveVerificationCoverageEntry {
    LiveVerificationCoverageEntry {
        event_id: format!("event-{provider_id}-{}", model.unwrap_or("star")),
        recorded_at: Utc::now(),
        test_name: "coverage-unit".to_string(),
        provider_id: provider_id.to_string(),
        provider_label: provider_label.to_string(),
        model: model.map(ToString::to_string),
        capabilities: vec!["unit".to_string()],
        expected_checkpoints: checkpoint_statuses.keys().cloned().collect(),
        result: LiveVerificationResult::Passed,
        retest_after: Utc::now() + Duration::days(1),
        jcode_version: "test".to_string(),
        jcode_git_hash: "test".to_string(),
        jcode_git_dirty: false,
        user_ready: false,
        readiness_gaps: Vec::new(),
        checkpoint_statuses,
        stage_statuses: Vec::new(),
        spend: None,
    }
}

fn strict_statuses(
    overrides: &[(&'static str, LiveVerificationStageStatus)],
) -> BTreeMap<String, LiveVerificationStageStatus> {
    let mut statuses = STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS
        .iter()
        .map(|checkpoint| {
            (
                (*checkpoint).to_string(),
                LiveVerificationStageStatus::Passed,
            )
        })
        .collect::<BTreeMap<_, _>>();
    for (checkpoint, status) in overrides {
        statuses.insert((*checkpoint).to_string(), *status);
    }
    statuses
}

#[test]
fn strict_live_provider_model_coverage_counts_only_exact_pairs_with_all_required_passed() {
    let mut latest = BTreeMap::new();
    let mut missing_tool_result = strict_statuses(&[]);
    missing_tool_result.remove(checkpoints::TOOL_RESULT_FOLLOWUP);
    latest.insert(
        "opencode-zen::model-a::partial".to_string(),
        coverage_entry("opencode", "OpenCode", Some("model-a"), missing_tool_result),
    );
    latest.insert(
        "opencode::model-a::tool-followup".to_string(),
        coverage_entry(
            "opencode-zen",
            "OpenCode Zen",
            Some("model-a"),
            BTreeMap::from([(
                checkpoints::TOOL_RESULT_FOLLOWUP.to_string(),
                LiveVerificationStageStatus::Passed,
            )]),
        ),
    );
    latest.insert(
        "opencode::model-b::failed-stream".to_string(),
        coverage_entry(
            "opencode",
            "OpenCode",
            Some("model-b"),
            strict_statuses(&[(
                checkpoints::STREAMING_CHAT_COMPLETION,
                LiveVerificationStageStatus::Failed,
            )]),
        ),
    );
    latest.insert(
        "opencode::*::catalog".to_string(),
        coverage_entry("opencode", "OpenCode", None, strict_statuses(&[])),
    );
    let coverage = LiveVerificationCoverage {
        schema_version: SCHEMA_VERSION,
        updated_at: Utc::now(),
        checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
        checkpoint_taxonomy: checkpoint_catalog_metadata(),
        latest,
    };

    let summary = strict_live_provider_model_coverage_summary(&coverage, "unit");
    assert_eq!(summary.total_provider_model_pairs, 2);
    assert_eq!(summary.covered_provider_model_pairs, 1);
    assert_eq!(summary.coverage_percent, 50.0);
    assert_eq!(summary.covered_pairs[0].provider_id, "opencode");
    assert_eq!(summary.covered_pairs[0].model, "model-a");
    assert_eq!(
        summary.covered_pairs[0].source_provider_ids,
        vec!["opencode".to_string(), "opencode-zen".to_string()]
    );
    assert_eq!(summary.uncovered_pairs[0].model, "model-b");
    assert_eq!(
        summary.uncovered_pairs[0]
            .non_passing_checkpoints
            .get(checkpoints::STREAMING_CHAT_COMPLETION),
        Some(&LiveVerificationStageStatus::Failed)
    );
    assert_eq!(summary.provider_only_entries, vec!["opencode::*::catalog"]);
    assert!(
        !summary
            .known_provider_ids_without_live_model_coverage
            .contains(&"opencode".to_string()),
        "observed providers should not be reported as having no live model evidence"
    );
}

#[test]
fn strict_coverage_keeps_passing_run_when_newer_run_skips_same_checkpoints() {
    // Regression: a full-tier doctor run records the strict checkpoints as
    // Passed; a later lighter-tier re-run records the *same* checkpoint ids
    // but with the API-dependent stages Skipped. The newer run must not
    // evict the older passing evidence during dedup, or the pair silently
    // drops out of READY even though it genuinely passed everything.
    let mut passing = coverage_entry(
        "anthropic-api",
        "Anthropic API",
        Some("claude-opus-4-8"),
        strict_statuses(&[]),
    );
    passing.recorded_at = Utc::now() - Duration::hours(2);

    // Newer run: identical checkpoint id set, but API stages skipped.
    let mut skipped = coverage_entry(
        "anthropic-api",
        "Anthropic API",
        Some("claude-opus-4-8"),
        strict_statuses(&[
            (
                checkpoints::NON_STREAMING_CHAT_COMPLETION,
                LiveVerificationStageStatus::Skipped,
            ),
            (
                checkpoints::STREAMING_CHAT_COMPLETION,
                LiveVerificationStageStatus::Skipped,
            ),
            (
                checkpoints::TOOL_CALL_PARSE,
                LiveVerificationStageStatus::Skipped,
            ),
            (
                checkpoints::TOOL_EXECUTION_LOOP,
                LiveVerificationStageStatus::Skipped,
            ),
            (
                checkpoints::TOOL_RESULT_FOLLOWUP,
                LiveVerificationStageStatus::Skipped,
            ),
            (
                checkpoints::REAL_JCODE_TOOL_SMOKE,
                LiveVerificationStageStatus::Skipped,
            ),
        ]),
    );
    skipped.recorded_at = Utc::now();

    let mut latest = BTreeMap::new();
    latest.insert(
        "anthropic-api::claude-opus-4-8::passing".to_string(),
        passing,
    );
    latest.insert(
        "anthropic-api::claude-opus-4-8::skipped".to_string(),
        skipped,
    );
    let coverage = LiveVerificationCoverage {
        schema_version: SCHEMA_VERSION,
        updated_at: Utc::now(),
        checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
        checkpoint_taxonomy: checkpoint_catalog_metadata(),
        latest,
    };

    let summary = strict_live_provider_model_coverage_summary(&coverage, "unit");
    assert_eq!(
        summary.covered_provider_model_pairs, 1,
        "the passing full-tier run must still promote the pair to READY"
    );
    assert_eq!(summary.covered_pairs[0].provider_id, "anthropic-api");
    assert_eq!(summary.covered_pairs[0].model, "claude-opus-4-8");

    // And the monitoring roster reflects it as READY with the OAuth/API-key
    // auth method recorded (anthropic-api is the direct API-key path).
    let entry = summary
        .provider_roster
        .iter()
        .find(|e| e.provider_id == "anthropic-api")
        .expect("anthropic-api should appear in the provider roster");
    assert_eq!(entry.status, "READY");
    assert_eq!(entry.auth_method, "API key");

    // The native OAuth Claude provider is labeled distinctly from the API one.
    let claude = summary
        .provider_roster
        .iter()
        .find(|e| e.provider_id == "claude")
        .expect("claude should appear in the provider roster");
    assert_eq!(claude.auth_method, "OAuth");
}

#[test]
fn strict_live_provider_model_coverage_report_names_required_e2e_checkpoints() {
    let coverage = LiveVerificationCoverage {
        schema_version: SCHEMA_VERSION,
        updated_at: Utc::now(),
        checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
        checkpoint_taxonomy: checkpoint_catalog_metadata(),
        latest: BTreeMap::new(),
    };

    let summary = strict_live_provider_model_coverage_summary(&coverage, "unit");
    let report = format_strict_live_provider_model_coverage_summary(&summary, 10);
    assert!(report.contains("0/0 provider+model pairs"));
    // The report names every required stage in the pipeline legend.
    for label in [
        "live catalog",
        "picker shows model",
        "model switch",
        "streaming reply",
        "tool-call parse",
        "tool execution",
        "tool-result followup",
        "real tool smoke",
    ] {
        assert!(report.contains(label), "report missing stage `{label}`");
    }
}

#[test]
fn issue_driven_live_provider_targets_report_covered_partial_and_missing_evidence() {
    let mut latest = BTreeMap::new();
    latest.insert(
        "xiaomi-mimo::mimo-v2.5::strict".to_string(),
        coverage_entry(
            "xiaomi-mimo",
            "Xiaomi MiMo",
            Some("mimo-v2.5"),
            strict_statuses(&[]),
        ),
    );
    latest.insert(
        "gemini::gemini-2.5-pro::partial".to_string(),
        coverage_entry(
            "gemini",
            "Google Gemini",
            Some("gemini-2.5-pro"),
            BTreeMap::from([(
                checkpoints::NON_STREAMING_CHAT_COMPLETION.to_string(),
                LiveVerificationStageStatus::Passed,
            )]),
        ),
    );
    let coverage = LiveVerificationCoverage {
        schema_version: SCHEMA_VERSION,
        updated_at: Utc::now(),
        checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
        checkpoint_taxonomy: checkpoint_catalog_metadata(),
        latest,
    };

    let summary = strict_live_provider_model_coverage_summary(&coverage, "unit");
    let xiaomi = summary
        .issue_driven_targets
        .iter()
        .find(|target| target.provider_id == "xiaomi-mimo")
        .expect("xiaomi target should be tracked");
    assert_eq!(xiaomi.status, "strict_covered");
    assert_eq!(xiaomi.covered_models, vec!["mimo-v2.5"]);
    assert_eq!(xiaomi.issue_refs, vec!["#223"]);

    let gemini = summary
        .issue_driven_targets
        .iter()
        .find(|target| target.provider_id == "gemini")
        .expect("gemini target should be tracked");
    assert_eq!(gemini.status, "observed_missing_strict_checkpoints");
    assert_eq!(gemini.observed_models, vec!["gemini-2.5-pro"]);
    assert!(
        gemini
            .missing_checkpoints_by_model
            .get("gemini-2.5-pro")
            .is_some_and(
                |missing| missing.contains(&checkpoints::MODEL_CATALOG_LIVE_ENDPOINT.to_string())
            )
    );

    let nvidia = summary
        .issue_driven_targets
        .iter()
        .find(|target| target.provider_id == "nvidia-nim")
        .expect("nvidia target should be tracked");
    assert_eq!(nvidia.status, "no_model_specific_live_evidence");

    let report = format_strict_live_provider_model_coverage_summary(&summary, 10);
    assert!(report.contains("Issue-tracked targets"));
    assert!(report.contains("[#223] xiaomi-mimo / mimo-v2.5: READY"));
}

#[test]
fn coverage_summary_lists_one_line_per_pair_without_glyph_bars() {
    let mut latest = BTreeMap::new();
    latest.insert(
        "zai::glm-4.5::strict".to_string(),
        coverage_entry("zai", "Z.AI", Some("glm-4.5"), strict_statuses(&[])),
    );
    let mut stuck = strict_statuses(&[]);
    stuck.insert(
        checkpoints::STREAMING_CHAT_COMPLETION.to_string(),
        LiveVerificationStageStatus::Failed,
    );
    latest.insert(
        "nvidia-nim::gemma::partial".to_string(),
        coverage_entry("nvidia-nim", "NVIDIA NIM", Some("gemma-4-31b"), stuck),
    );
    let coverage = LiveVerificationCoverage {
        schema_version: SCHEMA_VERSION,
        updated_at: Utc::now(),
        checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
        checkpoint_taxonomy: checkpoint_catalog_metadata(),
        latest,
    };
    let summary = strict_live_provider_model_coverage_summary(&coverage, "unit");
    let report = format_strict_live_provider_model_coverage_summary(&summary, 0);

    // No glyph bars: the old `+++++` / `~`/`.` rendering is gone.
    assert!(
        !report.contains("+++++"),
        "glyph bar should be gone:\n{report}"
    );
    assert!(
        !report.contains("In each bar"),
        "glyph legend should be gone:\n{report}"
    );
    // One line per pair: READY pair, then the stuck pair as `N/11`.
    let ready_line = report
        .lines()
        .find(|l| l.contains("zai / glm-4.5"))
        .expect("missing READY pair line");
    assert!(ready_line.trim_start().starts_with("READY"), "{ready_line}");
    let stuck_line = report
        .lines()
        .find(|l| l.contains("nvidia-nim / gemma-4-31b"))
        .expect("missing stuck pair line");
    assert!(stuck_line.contains("/11"), "{stuck_line}");
    assert!(stuck_line.contains("failed at"), "{stuck_line}");
    // The provider-monitor legend explains the ready/seen fraction.
    assert!(report.contains("ready/seen pairs"), "{report}");
}

#[test]
fn coverage_line_classifier_assigns_expected_styles() {
    use CoverageLineStyle::{Dim, Fail, Pass, Plain, Title, Warn};
    let cases = [
        ("Live provider/model readiness", Title),
        ("=============================", Title),
        ("READY: 30/79 provider+model pairs (38%) passed", Title),
        ("The pipeline (11 stages, in order):", Title),
        ("  A pair is READY only after every stage passes.", Plain),
        ("  READY  zai / glm-4.5    last tested 1 hour ago", Pass),
        (
            "  6/11   opencode / glm-5    failed at `streaming reply`; run ...",
            Fail,
        ),
        (
            "  0/11   fpt / x    stuck before `live catalog`; run ...",
            Warn,
        ),
        (
            "  fpt                       1/3     2 not ready (best 11/11, some stages skipped)",
            Warn,
        ),
        (
            "  minimax                   0/1     1 not ready (best 5/11, failed at chat reply)",
            Fail,
        ),
        (
            "  cerebras             API key  READY               yes      yes   1/3",
            Pass,
        ),
        (
            "  gemini               OAuth    in progress         no       -     0/3",
            Warn,
        ),
        (
            "  302ai                API key  no key              yes      -     0/0",
            Warn,
        ),
        (
            "  openai-compatible    API key  untested            yes      yes   0/0",
            Dim,
        ),
        (
            "  bedrock              API key  needs native suite  no       -     0/0",
            Dim,
        ),
        ("  [#223] xiaomi-mimo / mimo-v2.5: READY", Pass),
        ("  [#234] opencode-go / kimi-k2.5: no evidence yet", Dim),
        ("  [#110] minimax / MiniMax-M2.7: seen, not yet READY", Warn),
        ("Ledger: /home/x/coverage.json", Dim),
        ("✓ Credential loaded - Passed", Pass),
        ("✗ streaming chat completion - Failed", Fail),
    ];
    for (line, expected) in cases {
        assert_eq!(
            classify_provider_test_coverage_line(line),
            expected,
            "line classified wrong: {line:?}"
        );
    }
}
