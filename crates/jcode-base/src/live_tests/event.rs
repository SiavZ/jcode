// Purpose: Build timestamped evidence, stage verdicts, readiness gaps, build identity and bounded model samples.
// Invariants: Fingerprint supplied secrets and redact secret-like strings recursively before attaching evidence or metadata.
// Outbound module/file tree:
// crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: hex [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/live_tests/event.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/live_tests/coverage.rs
// ├── crates/jcode-base/src/live_tests/coverage_tests.rs
// ├── crates/jcode-base/src/live_tests/ledger.rs
// ├── crates/jcode-base/src/live_tests/provider_report.rs
// ├── crates/jcode-base/src/live_tests/strict.rs
// ├── crates/jcode-base/src/live_tests/strict_report.rs
// └── crates/jcode-base/src/live_tests/tests.rs
use super::{
    CHECKPOINT_TAXONOMY_VERSION, END_TO_END_CHECKPOINTS, SCHEMA_VERSION, end_to_end_checkpoint_ids,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const DEFAULT_RETEST_DAYS: i64 = 14;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveVerificationResult {
    Passed,
    Failed,
    Blocked,
    Skipped,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LiveVerificationStageStatus {
    Passed,
    Failed,
    Blocked,
    Skipped,
    NotRun,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveVerificationStage {
    pub name: String,
    pub status: LiveVerificationStageStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub evidence: Map<String, Value>,
}

impl LiveVerificationStage {
    pub fn new(name: impl Into<String>, status: LiveVerificationStageStatus) -> Self {
        Self {
            name: name.into(),
            status,
            duration_ms: None,
            evidence: Map::new(),
        }
    }

    pub fn passed(name: impl Into<String>) -> Self {
        Self::new(name, LiveVerificationStageStatus::Passed)
    }

    pub fn failed(name: impl Into<String>, error: impl Into<String>) -> Self {
        Self::new(name, LiveVerificationStageStatus::Failed).with_evidence(
            "error",
            Value::String(redact_secret_like_text(&error.into())),
        )
    }

    pub fn blocked(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(name, LiveVerificationStageStatus::Blocked).with_evidence(
            "reason",
            Value::String(redact_secret_like_text(&reason.into())),
        )
    }

    pub fn skipped(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(name, LiveVerificationStageStatus::Skipped).with_evidence(
            "reason",
            Value::String(redact_secret_like_text(&reason.into())),
        )
    }

    pub fn not_run(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(name, LiveVerificationStageStatus::NotRun).with_evidence(
            "reason",
            Value::String(redact_secret_like_text(&reason.into())),
        )
    }

    pub fn with_duration_ms(mut self, duration_ms: u64) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    pub fn with_evidence(mut self, key: impl Into<String>, value: Value) -> Self {
        self.evidence.insert(key.into(), sanitize_json_value(value));
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveVerificationAuth {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

impl LiveVerificationAuth {
    pub fn from_secret(
        source: impl Into<String>,
        env_key: Option<impl Into<String>>,
        secret: &str,
    ) -> Self {
        Self {
            source: source.into(),
            env_key: env_key.map(Into::into),
            fingerprint: fingerprint_secret(secret),
        }
    }

    pub fn non_secret(source: impl Into<String>, env_key: Option<impl Into<String>>) -> Self {
        Self {
            source: source.into(),
            env_key: env_key.map(Into::into),
            fingerprint: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveVerificationBuild {
    pub jcode_version: String,
    pub jcode_git_hash: String,
    pub jcode_git_date: String,
    pub jcode_git_dirty: bool,
    pub jcode_semver: String,
    pub os: String,
    pub arch: String,
    pub pid: u32,
}

impl LiveVerificationBuild {
    pub fn current() -> Self {
        let version = jcode_build_meta::version().to_string();
        Self {
            jcode_git_dirty: version.contains("dirty"),
            jcode_version: version,
            jcode_git_hash: jcode_build_meta::git_hash().to_string(),
            jcode_git_date: jcode_build_meta::git_date().to_string(),
            jcode_semver: jcode_build_meta::semver().to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            pid: std::process::id(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LiveVerificationEvent {
    pub schema_version: u32,
    pub event_id: String,
    pub recorded_at: DateTime<Utc>,
    pub test_name: String,
    pub provider_id: String,
    pub provider_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_checkpoints: Vec<String>,
    pub result: LiveVerificationResult,
    pub auth: LiveVerificationAuth,
    pub build: LiveVerificationBuild,
    pub retest_after: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<LiveVerificationStage>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
}

impl LiveVerificationEvent {
    pub fn new(
        test_name: impl Into<String>,
        provider_id: impl Into<String>,
        provider_label: impl Into<String>,
        auth: LiveVerificationAuth,
        result: LiveVerificationResult,
    ) -> Self {
        let recorded_at = Utc::now();
        let test_name = test_name.into();
        let provider_id = provider_id.into();
        let provider_label = provider_label.into();
        let event_id = event_id(&recorded_at, &test_name, &provider_id);
        Self {
            schema_version: SCHEMA_VERSION,
            event_id,
            recorded_at,
            test_name,
            provider_id,
            provider_label,
            endpoint: None,
            model: None,
            capabilities: Vec::new(),
            expected_checkpoints: Vec::new(),
            result,
            auth,
            build: LiveVerificationBuild::current(),
            retest_after: recorded_at + Duration::days(DEFAULT_RETEST_DAYS),
            stages: Vec::new(),
            metadata: Map::new(),
        }
    }

    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    pub fn with_capabilities<I, S>(mut self, capabilities: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capabilities = capabilities.into_iter().map(Into::into).collect();
        self.capabilities.sort();
        self.capabilities.dedup();
        self
    }

    pub fn with_retest_days(mut self, days: i64) -> Self {
        self.retest_after = self.recorded_at + Duration::days(days.max(1));
        self
    }

    pub fn with_expected_checkpoints<I, S>(mut self, checkpoints: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.expected_checkpoints = dedup_preserving_order(checkpoints.into_iter().map(Into::into));
        self
    }

    pub fn with_standard_end_to_end_checkpoints(self) -> Self {
        self.with_expected_checkpoints(end_to_end_checkpoint_ids())
            .with_metadata(
                "checkpoint_taxonomy_version",
                json!(CHECKPOINT_TAXONOMY_VERSION),
            )
    }

    pub fn with_stage(mut self, stage: LiveVerificationStage) -> Self {
        self.stages.push(stage);
        self
    }

    pub fn with_stages<I>(mut self, stages: I) -> Self
    where
        I: IntoIterator<Item = LiveVerificationStage>,
    {
        self.stages.extend(stages);
        self
    }

    pub fn with_metadata(mut self, key: impl Into<String>, value: Value) -> Self {
        self.metadata.insert(key.into(), sanitize_json_value(value));
        self
    }

    pub fn checkpoint_statuses(&self) -> BTreeMap<String, LiveVerificationStageStatus> {
        let mut statuses = BTreeMap::new();
        for checkpoint in &self.expected_checkpoints {
            statuses.insert(checkpoint.clone(), LiveVerificationStageStatus::NotRun);
        }
        for stage in &self.stages {
            statuses.insert(stage.name.clone(), stage.status);
        }
        statuses
    }

    pub fn readiness_gaps(&self) -> Vec<String> {
        let statuses = self.checkpoint_statuses();
        END_TO_END_CHECKPOINTS
            .iter()
            .filter(|definition| definition.required_for_user_ready)
            .filter(|definition| {
                self.expected_checkpoints
                    .iter()
                    .any(|checkpoint| checkpoint == definition.id)
            })
            .filter(|definition| {
                statuses.get(definition.id) != Some(&LiveVerificationStageStatus::Passed)
            })
            .map(|definition| definition.id.to_string())
            .collect()
    }

    pub fn user_ready(&self) -> bool {
        self.result == LiveVerificationResult::Passed && self.readiness_gaps().is_empty()
    }

    pub fn with_not_run_for_missing_expected_checkpoints(mut self, reason: &str) -> Self {
        let covered = self
            .stages
            .iter()
            .map(|stage| stage.name.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        let missing = self
            .expected_checkpoints
            .iter()
            .filter(|checkpoint| !covered.contains(checkpoint.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        for checkpoint in missing {
            self.stages
                .push(LiveVerificationStage::not_run(checkpoint, reason));
        }
        self
    }

    pub fn coverage_key(&self) -> String {
        let model = self.model.as_deref().unwrap_or("*");
        let capabilities = if self.capabilities.is_empty() {
            "unspecified".to_string()
        } else {
            self.capabilities.join("+")
        };
        format!("{}::{model}::{capabilities}", self.provider_id)
    }
}

fn dedup_preserving_order(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut deduped = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            deduped.push(item);
        }
    }
    deduped
}

pub fn fingerprint_secret(secret: &str) -> Option<String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    Some(format!("sha256:{}", hex::encode(hasher.finalize())))
}

fn event_id(recorded_at: &DateTime<Utc>, test_name: &str, provider_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(recorded_at.to_rfc3339().as_bytes());
    hasher.update(b"\0");
    hasher.update(test_name.as_bytes());
    hasher.update(b"\0");
    hasher.update(provider_id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("live_{}", &digest[..16])
}

fn sanitize_json_value(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact_secret_like_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(sanitize_json_value).collect()),
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .map(|(key, value)| (key, sanitize_json_value(value)))
                .collect(),
        ),
        other => other,
    }
}

fn redact_secret_like_text(text: &str) -> String {
    let trimmed = text.trim();
    if looks_secret_like(trimmed) {
        "[REDACTED_SECRET]".to_string()
    } else {
        text.to_string()
    }
}

fn looks_secret_like(text: &str) -> bool {
    if text.len() < 16 {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.starts_with("sk_")
        || lower.starts_with("oc_")
        || lower.starts_with("ghp_")
        || lower.starts_with("github_pat_")
        || lower.starts_with("ya29.")
        || lower.contains("api_key=")
        || lower.contains("authorization: bearer")
        || lower.contains("bearer ")
}

pub fn concise_model_sample(models: &[String], limit: usize) -> Value {
    let sample = models.iter().take(limit).cloned().collect::<Vec<String>>();
    json!({
        "count": models.len(),
        "sample": sample,
    })
}
