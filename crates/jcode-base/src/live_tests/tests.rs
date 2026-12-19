// Purpose: Check time labels, taxonomy, readiness gaps, secret fingerprints and event persistence.
// Invariants: Use temporary ledger paths and verify the submitted secret never appears in stored output.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::ledger::{COVERAGE_ENV, LEDGER_ENV};
use super::provider_report::{coverage_actor_label, humanize_time_ago};
use super::*;
use chrono::{Duration, Utc};
use std::path::Path;
use tempfile::TempDir;

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &Path) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value.as_os_str());
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => crate::env::set_var(self.key, value),
            None => crate::env::remove_var(self.key),
        }
    }
}

#[test]
fn humanize_time_ago_buckets_and_labels_actor() {
    use chrono::TimeZone;
    let now = Utc.with_ymd_and_hms(2026, 5, 30, 12, 0, 0).unwrap();
    assert!(humanize_time_ago(now - Duration::seconds(10), now).starts_with("just now"));
    assert!(humanize_time_ago(now - Duration::minutes(1), now).starts_with("1 minute ago"));
    assert!(humanize_time_ago(now - Duration::minutes(5), now).starts_with("5 minutes ago"));
    assert!(humanize_time_ago(now - Duration::hours(1), now).starts_with("1 hour ago"));
    assert!(humanize_time_ago(now - Duration::days(1), now).starts_with("1 day ago"));
    assert!(humanize_time_ago(now - Duration::days(3), now).starts_with("3 days ago"));
    assert!(humanize_time_ago(now - Duration::days(60), now).starts_with("2 months ago"));
    assert!(humanize_time_ago(now - Duration::days(400), now).starts_with("1 year ago"));
    // Absolute date is always appended.
    assert!(humanize_time_ago(now - Duration::days(3), now).contains("(2026-05-27)"));
    // Future timestamps don't go negative.
    assert!(humanize_time_ago(now + Duration::hours(1), now).starts_with("just now"));

    // Actor classification is evidence-based on the build flag/version.
    assert_eq!(
        coverage_actor_label(false, "v0.16.0"),
        "user (release build)"
    );
    assert_eq!(
        coverage_actor_label(true, "v0.16.0"),
        "developer (dev build)"
    );
    assert_eq!(
        coverage_actor_label(false, "v0.14.32-dev (f7149a4)"),
        "developer (dev build)"
    );
    assert_eq!(
        coverage_actor_label(false, "8d932fbd-dirty"),
        "developer (dev build)"
    );
}

#[test]
fn live_verification_ledger_writes_events_and_coverage_without_secret() {
    let temp = TempDir::new().expect("temp dir");
    let events_path = temp.path().join("events.jsonl");
    let coverage_path = temp.path().join("coverage.json");
    let _events = EnvGuard::set(LEDGER_ENV, &events_path);
    let _coverage = EnvGuard::set(COVERAGE_ENV, &coverage_path);
    let secret = "sk-live-secret-that-must-not-appear";

    let event = LiveVerificationEvent::new(
        "live_test",
        "opencode",
        "OpenCode Zen",
        LiveVerificationAuth::from_secret("test env", Some("OPENCODE_API_KEY"), secret),
        LiveVerificationResult::Passed,
    )
    .with_model("kimi-k2.6")
    .with_capabilities([
        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
        checkpoints::TOOL_CALL_PARSE,
    ])
    .with_expected_checkpoints([
        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
        checkpoints::TOOL_CALL_PARSE,
        checkpoints::STREAMING_CHAT_COMPLETION,
    ])
    .with_stage(
        LiveVerificationStage::passed(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT)
            .with_evidence("authorization", Value::String(format!("Bearer {secret}"))),
    )
    .with_not_run_for_missing_expected_checkpoints("not part of this unit test");

    let paths = append_event(&event).expect("append event");
    assert_eq!(paths.events, events_path);
    assert_eq!(paths.coverage, coverage_path);

    let raw_events = std::fs::read_to_string(&paths.events).expect("events raw");
    assert!(!raw_events.contains(secret));
    assert!(raw_events.contains("[REDACTED_SECRET]"));
    assert!(raw_events.contains("sha256:"));

    let raw_coverage = std::fs::read_to_string(&paths.coverage).expect("coverage raw");
    assert!(!raw_coverage.contains(secret));
    assert!(
        raw_coverage.contains("opencode::kimi-k2.6::model_catalog_live_endpoint+tool_call_parse")
    );
    assert!(raw_coverage.contains("readiness_gaps"));
    assert!(raw_coverage.contains("streaming_chat_completion"));
    assert!(raw_coverage.contains("checkpoint_taxonomy"));
    assert!(raw_coverage.contains("Auth UX key entry"));
}

#[test]
fn end_to_end_checkpoint_taxonomy_covers_user_ready_ladder() {
    let ids = end_to_end_checkpoint_ids().collect::<Vec<_>>();
    let unique = ids
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), unique.len(), "checkpoint ids must be unique");
    for required in [
        checkpoints::AUTH_UX_KEY_ENTRY,
        checkpoints::AUTH_CREDENTIAL_LOADED,
        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
        checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
        checkpoints::PICKER_LIVE_MODELS,
        checkpoints::PICKER_FALLBACK_LABELING,
        checkpoints::MODEL_SWITCH_ROUTE,
        checkpoints::STREAMING_CHAT_COMPLETION,
        checkpoints::TOOL_CALL_PARSE,
        checkpoints::TOOL_EXECUTION_LOOP,
        checkpoints::TOOL_RESULT_FOLLOWUP,
        checkpoints::REAL_JCODE_TOOL_SMOKE,
        checkpoints::REASONING_CAPABILITY,
        checkpoints::RESTART_PERSISTENCE,
        checkpoints::NEGATIVE_ERROR_UX,
        checkpoints::MODEL_CAPABILITY_MATRIX,
        checkpoints::COST_QUOTA_SAFETY,
    ] {
        assert!(unique.contains(required), "missing checkpoint {required}");
    }
    assert!(
        end_to_end_checkpoint_definitions()
            .iter()
            .any(|checkpoint| checkpoint.spends_balance),
        "taxonomy should identify balance-spending checkpoints"
    );

    // The reasoning_capability checkpoint is observe-only: it records what
    // the model exposed (streamed/opaque/none) but a provider that hides its
    // reasoning is still fully user-ready, so it must never gate readiness or
    // strict coverage.
    let reasoning = end_to_end_checkpoint_definitions()
        .iter()
        .find(|checkpoint| checkpoint.id == checkpoints::REASONING_CAPABILITY)
        .expect("reasoning_capability checkpoint must exist in the taxonomy");
    assert!(
        !reasoning.required_for_user_ready,
        "reasoning_capability must not be required for user-readiness"
    );
    assert!(
        !STRICT_PROVIDER_MODEL_COVERAGE_CHECKPOINTS.contains(&checkpoints::REASONING_CAPABILITY),
        "reasoning_capability must not be a strict-required checkpoint"
    );
}

#[test]
fn readiness_gaps_track_expected_checkpoints_not_yet_exercised() {
    let event = LiveVerificationEvent::new(
        "partial_live_test",
        "opencode",
        "OpenCode Zen",
        LiveVerificationAuth::non_secret("test", Some("OPENCODE_API_KEY")),
        LiveVerificationResult::Passed,
    )
    .with_expected_checkpoints([
        checkpoints::AUTH_CREDENTIAL_LOADED,
        checkpoints::STREAMING_CHAT_COMPLETION,
    ])
    .with_stage(LiveVerificationStage::passed(
        checkpoints::AUTH_CREDENTIAL_LOADED,
    ));

    assert_eq!(
        event.readiness_gaps(),
        vec![checkpoints::STREAMING_CHAT_COMPLETION.to_string()]
    );
    assert!(!event.user_ready());

    let complete = event.clone().with_stage(LiveVerificationStage::passed(
        checkpoints::STREAMING_CHAT_COMPLETION,
    ));
    assert!(complete.readiness_gaps().is_empty());
    assert!(complete.user_ready());
}

#[test]
fn auth_fingerprint_is_stable_and_non_reversible() {
    let a = fingerprint_secret("secret-value");
    let b = fingerprint_secret("secret-value");
    let c = fingerprint_secret("different-secret");
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert!(!a.unwrap().contains("secret-value"));
    assert_eq!(fingerprint_secret("   "), None);
}
