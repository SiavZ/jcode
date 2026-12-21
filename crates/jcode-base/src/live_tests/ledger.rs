// Purpose: Resolve ledger paths, append JSON events, update the latest coverage index and read saved coverage.
// Invariants: Append before updating the index and keep the checkpoint catalog and schema version in the snapshot.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// └── crates/jcode-base/src/live_tests/tests.rs
use super::*;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(super) const LEDGER_ENV: &str = "JCODE_LIVE_TEST_LEDGER";

pub(super) const COVERAGE_ENV: &str = "JCODE_LIVE_TEST_COVERAGE";

pub fn append_event(event: &LiveVerificationEvent) -> Result<LiveVerificationPaths> {
    let paths = LiveVerificationPaths::resolve()?;
    append_event_to_paths(event, &paths)?;
    Ok(paths)
}

pub(super) fn append_event_to_paths(
    event: &LiveVerificationEvent,
    paths: &LiveVerificationPaths,
) -> Result<()> {
    if let Some(parent) = paths.events.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create live test ledger dir {}", parent.display()))?;
    }
    let line = serde_json::to_string(event).context("serialize live verification event")?;
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&paths.events)
        .with_context(|| format!("open live test ledger {}", paths.events.display()))?;
    writeln!(file, "{line}").context("append live verification event")?;
    update_coverage(event, &paths.coverage)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveVerificationPaths {
    pub events: PathBuf,
    pub coverage: PathBuf,
}

impl LiveVerificationPaths {
    pub fn resolve() -> Result<Self> {
        let events = jcode_env::var(LEDGER_ENV)
            .ok()
            .map(PathBuf::from)
            .unwrap_or(crate::storage::app_config_dir()?.join("live-tests/events.jsonl"));
        let coverage = jcode_env::var(COVERAGE_ENV)
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                events
                    .parent()
                    .map(|parent| parent.join("coverage.json"))
                    .unwrap_or_else(|| PathBuf::from("coverage.json"))
            });
        Ok(Self { events, coverage })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveVerificationCoverage {
    pub schema_version: u32,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub checkpoint_taxonomy_version: u32,
    #[serde(default)]
    pub checkpoint_taxonomy: Value,
    #[serde(default)]
    pub latest: BTreeMap<String, LiveVerificationCoverageEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveVerificationCoverageEntry {
    pub event_id: String,
    pub recorded_at: DateTime<Utc>,
    pub test_name: String,
    pub provider_id: String,
    pub provider_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_checkpoints: Vec<String>,
    pub result: LiveVerificationResult,
    pub retest_after: DateTime<Utc>,
    pub jcode_version: String,
    pub jcode_git_hash: String,
    pub jcode_git_dirty: bool,
    #[serde(default)]
    pub user_ready: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readiness_gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub checkpoint_statuses: BTreeMap<String, LiveVerificationStageStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stage_statuses: Vec<String>,
    /// Run-level `spend` metadata, including zero-call doctor runs. Keep it
    /// verbatim so updating the snapshot does not strip new provider fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend: Option<Value>,
}

fn update_coverage(event: &LiveVerificationEvent, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create live test coverage dir {}", parent.display()))?;
    }
    let mut coverage = if path.exists() {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("read live test coverage {}", path.display()))?;
        serde_json::from_str::<LiveVerificationCoverage>(&raw).unwrap_or_else(|_| {
            LiveVerificationCoverage {
                schema_version: SCHEMA_VERSION,
                updated_at: Utc::now(),
                checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
                checkpoint_taxonomy: checkpoint_catalog_metadata(),
                latest: BTreeMap::new(),
            }
        })
    } else {
        LiveVerificationCoverage {
            schema_version: SCHEMA_VERSION,
            updated_at: Utc::now(),
            checkpoint_taxonomy_version: CHECKPOINT_TAXONOMY_VERSION,
            checkpoint_taxonomy: checkpoint_catalog_metadata(),
            latest: BTreeMap::new(),
        }
    };

    coverage.schema_version = SCHEMA_VERSION;
    coverage.updated_at = Utc::now();
    coverage.checkpoint_taxonomy_version = CHECKPOINT_TAXONOMY_VERSION;
    coverage.checkpoint_taxonomy = checkpoint_catalog_metadata();
    let checkpoint_statuses = event.checkpoint_statuses();
    let readiness_gaps = event.readiness_gaps();
    coverage.latest.insert(
        event.coverage_key(),
        LiveVerificationCoverageEntry {
            event_id: event.event_id.clone(),
            recorded_at: event.recorded_at,
            test_name: event.test_name.clone(),
            provider_id: event.provider_id.clone(),
            provider_label: event.provider_label.clone(),
            model: event.model.clone(),
            capabilities: event.capabilities.clone(),
            expected_checkpoints: event.expected_checkpoints.clone(),
            result: event.result.clone(),
            retest_after: event.retest_after,
            jcode_version: event.build.jcode_version.clone(),
            jcode_git_hash: event.build.jcode_git_hash.clone(),
            jcode_git_dirty: event.build.jcode_git_dirty,
            user_ready: event.user_ready(),
            readiness_gaps,
            checkpoint_statuses,
            stage_statuses: event
                .stages
                .iter()
                .map(|stage| format!("{}:{:?}", stage.name, stage.status))
                .collect(),
            spend: event.metadata.get("spend").cloned(),
        },
    );
    let serialized = serde_json::to_string_pretty(&coverage)
        .context("serialize live verification coverage summary")?;
    std::fs::write(path, serialized)
        .with_context(|| format!("write live test coverage {}", path.display()))?;
    Ok(())
}

pub fn load_coverage(coverage_path: Option<&Path>) -> Result<(LiveVerificationCoverage, PathBuf)> {
    let path = if let Some(path) = coverage_path {
        path.to_path_buf()
    } else {
        LiveVerificationPaths::resolve()?.coverage
    };
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("read live test coverage {}", path.display()))?;
    let coverage = serde_json::from_str::<LiveVerificationCoverage>(&raw)
        .with_context(|| format!("parse live test coverage {}", path.display()))?;
    Ok((coverage, path))
}
