// Purpose: Label checkpoints, describe replay and reasoning evidence and format probe error chains.
// Invariants: Account for successful reasoning usage and mark failed observations skipped so they cannot fail a turn.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
use super::report::{DoctorCheck, DoctorSpend};
use jcode_base::live_tests::{LiveVerificationStage, checkpoints};

const FULL_PIPELINE_LABELS: &[(&str, &str)] = &[
    (checkpoints::AUTH_CREDENTIAL_LOADED, "Credential loaded"),
    (
        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
        "Live model catalog endpoint",
    ),
    (
        checkpoints::CATALOG_HOT_RELOAD_CURRENT_SESSION,
        "Catalog hot reload in current session",
    ),
    (checkpoints::PICKER_LIVE_MODELS, "Picker shows live models"),
    (
        checkpoints::PICKER_FALLBACK_LABELING,
        "Picker fallback labeling",
    ),
    (checkpoints::MODEL_SWITCH_ROUTE, "Model switch route"),
    (
        checkpoints::NON_STREAMING_CHAT_COMPLETION,
        "Non-streaming chat completion",
    ),
    (
        checkpoints::STREAMING_CHAT_COMPLETION,
        "Streaming chat completion",
    ),
    (checkpoints::TOOL_CALL_PARSE, "Tool-call parse"),
    (checkpoints::TOOL_EXECUTION_LOOP, "Tool execution loop"),
    (checkpoints::TOOL_RESULT_FOLLOWUP, "Tool-result followup"),
    (checkpoints::REAL_JCODE_TOOL_SMOKE, "Real Jcode tool smoke"),
    (checkpoints::REASONING_CAPABILITY, "Reasoning capability"),
];

pub(super) fn label_for(checkpoint: &str) -> &'static str {
    FULL_PIPELINE_LABELS
        .iter()
        .find(|(id, _)| *id == checkpoint)
        .map(|(_, label)| *label)
        .unwrap_or("Checkpoint")
}

/// Human-readable detail for a passed tool-smoke stage, surfacing whether the
/// multi-call thought-signature replay phase was exercised. The native tool
/// smoke records `multi_tool_replay` as `verified` (a two-`functionCall`
/// history was replayed and accepted, the shape that reproduces the
/// "missing a thought_signature ... position N" 400) or `skipped` (the model
/// declined a second tool call). Surfacing it keeps the coverage observable in
/// the doctor report instead of collapsing to a generic pass string.
pub(super) fn tool_stage_detail(stage: &jcode_base::live_tests::LiveVerificationStage) -> String {
    let multi = match stage
        .evidence
        .get("multi_tool_replay")
        .and_then(|value| value.as_str())
    {
        Some("verified") => "multi-call signature replay verified",
        Some("skipped") => "multi-call signature replay skipped (no 2nd tool call)",
        _ => "",
    };
    let parallel = match stage
        .evidence
        .get("parallel_tool_calls")
        .and_then(|value| value.as_str())
    {
        Some("verified") => "parallel tool calls verified",
        Some("skipped") => "parallel tool calls skipped (single call)",
        _ => "",
    };
    let mut detail = "tool call parsed and executed".to_string();
    for part in [multi, parallel] {
        if !part.is_empty() {
            detail.push_str("; ");
            detail.push_str(part);
        }
    }
    detail
}

/// Human-readable detail for a passed reasoning-capability stage. The stage
/// records `reasoning_capability` as `streamed` (visible reasoning text),
/// `opaque` (no text but a reasoning signal: thought signature, reasoning item,
/// or reasoning tokens), or `none` (neither). All three are passes; `opaque` and
/// `none` are legitimate because providers like Gemini-3 and OpenAI hide their
/// reasoning. Surfacing the classification keeps the observation visible in the
/// doctor report.
pub(super) fn reasoning_stage_detail(
    stage: &jcode_base::live_tests::LiveVerificationStage,
) -> String {
    match stage
        .evidence
        .get("reasoning_capability")
        .and_then(|value| value.as_str())
    {
        Some("streamed") => "reasoning streamed (visible thinking text)".to_string(),
        Some("opaque") => {
            "reasoning hidden but signaled (opaque: thought signature / reasoning item)".to_string()
        }
        Some("none") => "no reasoning signal observed (model hides or skips reasoning)".to_string(),
        _ => "reasoning turn completed".to_string(),
    }
}

/// Fold a reasoning-capability probe result into a [`DoctorCheck`], honoring the
/// observe-only contract.
///
/// A clean turn records a passed checkpoint carrying the `streamed`/`opaque`/
/// `none` classification (all three are passes; hiding reasoning is legitimate).
/// A probe *error* (network, or a turn that did not complete with a coherent
/// answer) is recorded as **skipped**, never failed: this checkpoint must never
/// flip a provider to "not user-ready", and it is not part of the strict
/// coverage ladder, so an observational miss should not fail the tier. The
/// broader chat/streaming checkpoints already guard turn completion.
pub(super) fn push_reasoning_check(
    result: anyhow::Result<LiveVerificationStage>,
    checks: &mut Vec<DoctorCheck>,
    spend: &mut DoctorSpend,
) {
    match result {
        Ok(stage) => {
            spend.accumulate(stage.evidence.get("usage"), stage.evidence.get("cost"));
            let detail = reasoning_stage_detail(&stage);
            checks.push(DoctorCheck::passed(
                checkpoints::REASONING_CAPABILITY,
                label_for(checkpoints::REASONING_CAPABILITY),
                detail,
            ));
        }
        Err(error) => checks.push(DoctorCheck::skipped(
            checkpoints::REASONING_CAPABILITY,
            label_for(checkpoints::REASONING_CAPABILITY),
            format!(
                "observe-only reasoning probe did not complete: {}",
                format_error_chain(&error)
            ),
        )),
    }
}

/// Checkpoints that require a real API response and are therefore skipped on the
/// offline/catalog tiers.
pub(super) const API_DEPENDENT_CHECKPOINTS: &[&str] = &[
    checkpoints::NON_STREAMING_CHAT_COMPLETION,
    checkpoints::STREAMING_CHAT_COMPLETION,
    checkpoints::TOOL_CALL_PARSE,
    checkpoints::TOOL_EXECUTION_LOOP,
    checkpoints::TOOL_RESULT_FOLLOWUP,
    checkpoints::REAL_JCODE_TOOL_SMOKE,
    checkpoints::REASONING_CAPABILITY,
];

pub(super) fn truncate_list(models: &[String]) -> String {
    let shown: Vec<&str> = models.iter().take(8).map(String::as_str).collect();
    let mut out = shown.join(", ");
    if models.len() > shown.len() {
        out.push_str(&format!(", +{} more", models.len() - shown.len()));
    }
    out
}

/// Render an `anyhow::Error` as its full cause chain (`outer: cause: root`).
///
/// The doctor wraps probe failures with high-level context (e.g. "open native
/// provider stream"), so `format_error_chain(&error)` alone shows only that outer label
/// and hides the actionable root cause (the live HTTP/JSON error). Joining the
/// chain surfaces the real reason a checkpoint failed in the report and ledger.
pub(super) fn format_error_chain(error: &anyhow::Error) -> String {
    let mut parts: Vec<String> = Vec::new();
    for cause in error.chain() {
        let message = cause.to_string();
        // Skip empty or exact-duplicate adjacent frames so the chain stays tight.
        if message.trim().is_empty() {
            continue;
        }
        if parts.last().map(String::as_str) == Some(message.as_str()) {
            continue;
        }
        parts.push(message);
    }
    if parts.is_empty() {
        error.to_string()
    } else {
        parts.join(": ")
    }
}
