// Purpose: Represent tiers and checkpoint results, aggregate spend and append verification events.
// Invariants: Require full coverage for strict success and report ledger write failures without discarding the diagnostic result.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-base/src/live_tests.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
use jcode_base::live_tests::{
    self, LiveVerificationAuth, LiveVerificationEvent, LiveVerificationResult,
    LiveVerificationStage, LiveVerificationStageStatus,
};

/// How much of the strict pipeline to exercise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoctorTier {
    /// No key, no network, no spend. Validates jcode-side wiring only.
    Offline,
    /// Needs a key, negligible spend. Adds the live model catalog fetch.
    Catalog,
    /// Needs a key, spends balance. Adds chat, streaming, and tool-call checkpoints.
    Full,
}

impl DoctorTier {
    pub fn requires_api_key(self) -> bool {
        !matches!(self, DoctorTier::Offline)
    }

    pub fn spends_balance(self) -> bool {
        matches!(self, DoctorTier::Full)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DoctorTier::Offline => "offline",
            DoctorTier::Catalog => "catalog",
            DoctorTier::Full => "full",
        }
    }
}

impl std::str::FromStr for DoctorTier {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "offline" => Ok(DoctorTier::Offline),
            "catalog" => Ok(DoctorTier::Catalog),
            "full" => Ok(DoctorTier::Full),
            other => Err(format!(
                "unknown tier `{other}` (expected offline, catalog, or full)"
            )),
        }
    }
}

/// One checkpoint result in a doctor run.
#[derive(Clone, Debug)]
pub struct DoctorCheck {
    pub checkpoint: &'static str,
    pub label: &'static str,
    pub status: LiveVerificationStageStatus,
    /// Human-readable detail (failure reason, evidence summary, or skip reason).
    pub detail: String,
}

impl DoctorCheck {
    pub(super) fn passed(
        checkpoint: &'static str,
        label: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            checkpoint,
            label,
            status: LiveVerificationStageStatus::Passed,
            detail: detail.into(),
        }
    }

    pub(super) fn failed(
        checkpoint: &'static str,
        label: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            checkpoint,
            label,
            status: LiveVerificationStageStatus::Failed,
            detail: detail.into(),
        }
    }

    pub(super) fn skipped(
        checkpoint: &'static str,
        label: &'static str,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            checkpoint,
            label,
            status: LiveVerificationStageStatus::Skipped,
            detail: detail.into(),
        }
    }

    pub fn is_failure(&self) -> bool {
        matches!(
            self.status,
            LiveVerificationStageStatus::Failed | LiveVerificationStageStatus::Blocked
        )
    }
}

/// The complete result of a doctor run for one provider/model.
#[derive(Clone, Debug)]
pub struct DoctorReport {
    pub provider_id: String,
    pub provider_label: String,
    pub model: String,
    pub tier: DoctorTier,
    pub checks: Vec<DoctorCheck>,
    /// True when every required checkpoint for the chosen tier passed.
    pub tier_passed: bool,
    /// True when every strict checkpoint passed (only possible on the full tier).
    pub strict_passed: bool,
    /// Token/cost spend incurred by this run's billable API calls.
    pub spend: DoctorSpend,
}

/// Tokens and (when the provider reports it) dollar cost spent by a doctor run.
///
/// Aggregated across every billable call in the run (non-streaming chat,
/// streaming chat, and the tool-call round-trip on the `full` tier). Lighter
/// tiers leave this empty/zeroed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DoctorSpend {
    /// Number of billable API calls made.
    pub billable_calls: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    /// Sum of provider-reported `cost` (USD), when present. `None` if no call
    /// reported a cost field.
    pub reported_cost_usd: Option<f64>,
    /// True when at least one billable call reported a token count.
    pub has_token_data: bool,
}

impl DoctorSpend {
    /// Fold one API response's `usage`/`cost` JSON into the running total.
    pub(super) fn accumulate(
        &mut self,
        usage: Option<&serde_json::Value>,
        cost: Option<&serde_json::Value>,
    ) {
        self.billable_calls += 1;
        if let Some(usage) = usage {
            let prompt = usage
                .get("prompt_tokens")
                .or_else(|| usage.get("input_tokens"))
                .and_then(serde_json::Value::as_u64);
            let completion = usage
                .get("completion_tokens")
                .or_else(|| usage.get("output_tokens"))
                .and_then(serde_json::Value::as_u64);
            let total = usage
                .get("total_tokens")
                .and_then(serde_json::Value::as_u64)
                .or_else(|| match (prompt, completion) {
                    (Some(p), Some(c)) => Some(p + c),
                    _ => None,
                });
            if let Some(prompt) = prompt {
                self.prompt_tokens += prompt;
                self.has_token_data = true;
            }
            if let Some(completion) = completion {
                self.completion_tokens += completion;
                self.has_token_data = true;
            }
            if let Some(total) = total {
                self.total_tokens += total;
                self.has_token_data = true;
            }
        }
        if let Some(cost) = cost.and_then(serde_json::Value::as_f64) {
            *self.reported_cost_usd.get_or_insert(0.0) += cost;
        }
    }

    /// Serialize for persistence into the ledger event metadata.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "billable_calls": self.billable_calls,
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "total_tokens": self.total_tokens,
            "reported_cost_usd": self.reported_cost_usd,
            "has_token_data": self.has_token_data,
        })
    }

    /// One-line, human-readable spend summary for the doctor output.
    pub fn human_summary(&self) -> String {
        if self.billable_calls == 0 {
            return "no billable API calls (no balance spent)".to_string();
        }
        let calls = format!(
            "{} billable API call{}",
            self.billable_calls,
            if self.billable_calls == 1 { "" } else { "s" }
        );
        let tokens = if self.has_token_data {
            format!(
                ", {} tokens ({} in + {} out)",
                self.total_tokens, self.prompt_tokens, self.completion_tokens
            )
        } else {
            ", token usage not reported by provider".to_string()
        };
        let cost = match self.reported_cost_usd {
            Some(cost) => format!(", provider-reported cost ${cost:.6}"),
            None => ", cost not reported by provider".to_string(),
        };
        format!("{calls}{tokens}{cost}")
    }
}

impl DoctorReport {
    pub fn first_failure(&self) -> Option<&DoctorCheck> {
        self.checks.iter().find(|check| check.is_failure())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finish_report(
    provider_id: String,
    provider_label: String,
    model: String,
    tier: DoctorTier,
    checks: Vec<DoctorCheck>,
    spend: DoctorSpend,
    auth: LiveVerificationAuth,
) -> DoctorReport {
    // A tier passes when none of its non-skipped checks failed.
    let tier_passed = !checks.iter().any(|check| check.is_failure());
    // Strict passes only on the full tier with every strict checkpoint passed.
    let strict_passed = tier == DoctorTier::Full
        && live_tests::strict_provider_model_coverage_checkpoint_ids().all(|checkpoint| {
            checks.iter().any(|check| {
                check.checkpoint == checkpoint
                    && check.status == LiveVerificationStageStatus::Passed
            })
        });

    record_event(
        &provider_id,
        &provider_label,
        &model,
        tier,
        &checks,
        &spend,
        auth,
        strict_passed || tier_passed,
    );

    DoctorReport {
        provider_id,
        provider_label,
        model,
        tier,
        checks,
        tier_passed,
        strict_passed,
        spend,
    }
}

#[allow(clippy::too_many_arguments)]
fn record_event(
    provider_id: &str,
    provider_label: &str,
    model: &str,
    tier: DoctorTier,
    checks: &[DoctorCheck],
    spend: &DoctorSpend,
    auth: LiveVerificationAuth,
    overall_passed: bool,
) {
    let mut stages: Vec<LiveVerificationStage> = Vec::new();
    let mut expected: Vec<&'static str> = Vec::new();
    let mut capabilities: Vec<&'static str> = Vec::new();
    for check in checks {
        expected.push(check.checkpoint);
        let stage = match check.status {
            LiveVerificationStageStatus::Passed => {
                capabilities.push(check.checkpoint);
                LiveVerificationStage::passed(check.checkpoint)
                    .with_evidence("detail", serde_json::json!(check.detail))
            }
            LiveVerificationStageStatus::Failed => {
                LiveVerificationStage::failed(check.checkpoint, check.detail.clone())
            }
            LiveVerificationStageStatus::Skipped => {
                LiveVerificationStage::skipped(check.checkpoint, check.detail.clone())
            }
            LiveVerificationStageStatus::Blocked => {
                LiveVerificationStage::blocked(check.checkpoint, check.detail.clone())
            }
            LiveVerificationStageStatus::NotRun => {
                LiveVerificationStage::not_run(check.checkpoint, check.detail.clone())
            }
        };
        stages.push(stage);
    }

    let result = if overall_passed {
        LiveVerificationResult::Passed
    } else {
        LiveVerificationResult::Failed
    };

    let mut event = LiveVerificationEvent::new(
        "provider_doctor_strict_e2e",
        provider_id,
        provider_label,
        auth,
        result,
    )
    .with_expected_checkpoints(expected)
    .with_capabilities(capabilities)
    .with_stages(stages)
    .with_metadata("doctor_tier", serde_json::json!(tier.as_str()))
    .with_metadata(
        "checkpoint_taxonomy_version",
        serde_json::json!(live_tests::CHECKPOINT_TAXONOMY_VERSION),
    )
    .with_metadata("spend", spend.to_json());
    if !model.trim().is_empty() {
        event = event.with_model(model.to_string());
    }
    if let Err(error) = live_tests::append_event(&event) {
        eprintln!("provider-doctor: failed to record live verification event: {error}");
    }
}
