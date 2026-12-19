// Purpose: Run tiered Google OAuth diagnostics with Antigravity routing and model selection.
// Invariants: Skip aliases when choosing a probe model and keep account evidence free of tokens.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/antigravity.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
use super::checks::*;
use super::report::*;
use super::wiring::{WiringContract, run_wiring_checks_for_contract};
use crate::live_provider_probes::{
    run_live_antigravity_native_reasoning_smoke, run_live_antigravity_native_smoke,
    run_live_antigravity_native_stream_smoke, run_live_antigravity_native_tool_smoke,
};
use jcode_base::live_tests::{LiveVerificationAuth, checkpoints};

/// The wiring contract for the native Antigravity (Google OAuth Cloud Code)
/// provider.
///
/// `antigravity` activates the `Antigravity` runtime and routes through the
/// `antigravity:` model-switch prefix; its live-catalog routes carry the
/// `https` api_method (parsed as `ModelRouteApiMethod::Antigravity`) and
/// the `Antigravity` provider label.
pub(super) fn native_antigravity_wiring_contract() -> WiringContract {
    WiringContract {
        api_method: "https".to_string(),
        route_provider: "Antigravity".to_string(),
        expected_runtime: "antigravity",
        expected_namespace: None,
        switch_prefix: "antigravity:".to_string(),
    }
}

/// Credential descriptor for the native Antigravity doctor. Antigravity uses
/// Google OAuth tokens minted by `jcode login --provider antigravity`; the
/// tokens rotate and are never persisted here, so we record only the source
/// (and the resolved Google account email when available) without a secret.
pub(super) fn native_antigravity_auth(account: &str) -> LiveVerificationAuth {
    let source = if account.trim().is_empty() {
        "Antigravity Google OAuth via auth.json".to_string()
    } else {
        format!("Antigravity Google OAuth ({account}) via auth.json")
    };
    LiveVerificationAuth::non_secret(source, None::<String>)
}

/// Pick the cheapest sensible Antigravity model from a catalog for a smoke run.
///
/// Prefers a Gemini Flash tier (cheapest, and the backend's native path that
/// accepts every schema construct jcode emits), then any Gemini model, then any
/// available catalog model. Returns `None` when the catalog is empty, letting
/// the caller fall back to the runtime default.
pub(super) fn cheapest_antigravity_model(catalog_models: &[String]) -> Option<String> {
    let is_alias = |m: &&String| m.trim().is_empty() || m.trim() == "default";
    if let Some(flash) = catalog_models.iter().filter(|m| !is_alias(m)).find(|m| {
        let lower = m.to_ascii_lowercase();
        lower.starts_with("gemini") && lower.contains("flash")
    }) {
        return Some(flash.clone());
    }
    if let Some(gemini) = catalog_models
        .iter()
        .filter(|m| !is_alias(m))
        .find(|m| m.to_ascii_lowercase().starts_with("gemini"))
    {
        return Some(gemini.clone());
    }
    catalog_models.iter().find(|m| !is_alias(m)).cloned()
}

/// Run the strict provider/model diagnostic for the **native Antigravity**
/// provider.
///
/// The native-runtime counterpart to [`super::run_provider_e2e`] for Antigravity:
/// instead of driving an OpenAI-compatible HTTP shim, it exercises the
/// production [`jcode_provider_antigravity_runtime::AntigravityProvider`] runtime end to end (Google OAuth token
/// load/refresh, project resolution, the live `fetchAvailableModels` catalog,
/// request shaping, the per-model schema normalization, the Gemini->StreamEvent
/// translation, and Gemini-3 thought-signature tool round-trips). It records the
/// same strict checkpoints so the coverage ledger can promote `antigravity` to
/// READY exactly like a doctor-drivable provider.
pub async fn run_antigravity_native_e2e(
    _provider_id: &str,
    requested_model: Option<&str>,
    tier: DoctorTier,
) -> anyhow::Result<DoctorReport> {
    use jcode_base::provider::Provider;
    use jcode_provider_antigravity_runtime::AntigravityProvider;

    // All aliases use the single Antigravity login identity.
    let provider_label = jcode_base::auth::lifecycle::provider_display_label(Some("antigravity"))
        .unwrap_or_else(|| "Antigravity".to_string());
    let provider_id = "antigravity".to_string();
    let mut checks: Vec<DoctorCheck> = Vec::new();

    let runtime = AntigravityProvider::new();

    // --- Stage 1: credential resolution (Google OAuth tokens) ---
    let mut account = String::new();
    if tier.requires_api_key() {
        match runtime.resolve_account_for_doctor().await {
            Ok(resolved) => {
                account = resolved;
                let detail = if account.trim().is_empty() {
                    "Resolved Antigravity Google OAuth credential".to_string()
                } else {
                    format!("Resolved Antigravity Google OAuth credential ({account})")
                };
                checks.push(DoctorCheck::passed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    detail,
                ));
            }
            Err(error) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    format!(
                        "could not resolve an Antigravity credential: {error}. \
                         Run `jcode login --provider antigravity` to sign in."
                    ),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_antigravity_auth(&account),
                ));
            }
        }
    } else {
        checks.push(DoctorCheck::skipped(
            checkpoints::AUTH_CREDENTIAL_LOADED,
            label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
            "offline tier: no credential required".to_string(),
        ));
    }

    // --- Stage 2: live model catalog (or synthetic for offline) ---
    let catalog_models: Vec<String> = if tier.requires_api_key() {
        match runtime.fetch_live_model_ids_for_doctor().await {
            Ok(models) if !models.is_empty() => {
                checks.push(DoctorCheck::passed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format!("{} live model(s) returned", models.len()),
                ));
                models
            }
            Ok(_) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    "live Antigravity catalog returned no available models".to_string(),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_antigravity_auth(&account),
                ));
            }
            Err(error) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format_error_chain(&error),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_antigravity_auth(&account),
                ));
            }
        }
    } else {
        checks.push(DoctorCheck::skipped(
            checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
            label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
            "offline tier: using known Antigravity model ids (no network)".to_string(),
        ));
        runtime
            .available_models()
            .into_iter()
            .map(str::to_string)
            .collect()
    };

    // Pick the model under test. Without an explicit request, prefer the
    // cheapest Gemini Flash tier (cheapest + native path) so the live smoke run
    // spends as little quota as possible.
    let default_model = runtime.model();
    let selected = match requested_model.map(str::trim).filter(|m| !m.is_empty()) {
        Some(model) => {
            if tier.requires_api_key() && !catalog_models.iter().any(|m| m == model) {
                checks.push(DoctorCheck::failed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format!(
                        "requested model `{model}` is not in the live catalog ({} model(s): {})",
                        catalog_models.len(),
                        truncate_list(&catalog_models)
                    ),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    model.to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_antigravity_auth(&account),
                ));
            }
            model.to_string()
        }
        None => cheapest_antigravity_model(&catalog_models)
            .or_else(|| {
                catalog_models
                    .iter()
                    .find(|m| **m == default_model)
                    .cloned()
            })
            .or_else(|| catalog_models.first().cloned())
            .unwrap_or(default_model),
    };

    // --- Stage 3: auth-lifecycle wiring (catalog reload, picker, fallback, switch) ---
    run_wiring_checks_for_contract(
        &provider_id,
        &native_antigravity_wiring_contract(),
        &selected,
        &catalog_models,
        &mut checks,
    );

    // --- Stage 4: API-dependent checkpoints (live native runtime) ---
    let mut spend = DoctorSpend::default();
    if tier == DoctorTier::Full {
        run_native_antigravity_api_checks(&selected, &mut checks, &mut spend).await;
    } else {
        for checkpoint in API_DEPENDENT_CHECKPOINTS {
            checks.push(DoctorCheck::skipped(
                checkpoint,
                label_for(checkpoint),
                format!(
                    "{} tier: requires --tier full (spends quota)",
                    tier.as_str()
                ),
            ));
        }
    }

    Ok(finish_report(
        provider_id,
        provider_label,
        selected,
        tier,
        checks,
        spend,
        native_antigravity_auth(&account),
    ))
}

/// Drive the three live native-Antigravity probes and fold their results into
/// the six API-dependent checkpoints, mirroring `run_native_claude_api_checks`.
async fn run_native_antigravity_api_checks(
    selected: &str,
    checks: &mut Vec<DoctorCheck>,
    spend: &mut DoctorSpend,
) {
    // Non-streaming completion.
    match run_live_antigravity_native_smoke(selected).await {
        Ok(stage) => {
            spend.accumulate(stage.evidence.get("usage"), stage.evidence.get("cost"));
            checks.push(DoctorCheck::passed(
                checkpoints::NON_STREAMING_CHAT_COMPLETION,
                label_for(checkpoints::NON_STREAMING_CHAT_COMPLETION),
                "received expected completion".to_string(),
            ));
        }
        Err(error) => checks.push(DoctorCheck::failed(
            checkpoints::NON_STREAMING_CHAT_COMPLETION,
            label_for(checkpoints::NON_STREAMING_CHAT_COMPLETION),
            format_error_chain(&error),
        )),
    }

    // Streaming completion.
    match run_live_antigravity_native_stream_smoke(selected).await {
        Ok(stage) => {
            spend.accumulate(stage.evidence.get("usage"), stage.evidence.get("cost"));
            checks.push(DoctorCheck::passed(
                checkpoints::STREAMING_CHAT_COMPLETION,
                label_for(checkpoints::STREAMING_CHAT_COMPLETION),
                "received expected streamed completion".to_string(),
            ));
        }
        Err(error) => checks.push(DoctorCheck::failed(
            checkpoints::STREAMING_CHAT_COMPLETION,
            label_for(checkpoints::STREAMING_CHAT_COMPLETION),
            format_error_chain(&error),
        )),
    }

    // Tool call + derived execution/result/smoke checkpoints (one round-trip).
    match run_live_antigravity_native_tool_smoke(selected).await {
        Ok(stage) => {
            spend.accumulate(stage.evidence.get("usage"), stage.evidence.get("cost"));
            let detail = tool_stage_detail(&stage);
            for checkpoint in [
                checkpoints::TOOL_CALL_PARSE,
                checkpoints::TOOL_EXECUTION_LOOP,
                checkpoints::TOOL_RESULT_FOLLOWUP,
                checkpoints::REAL_JCODE_TOOL_SMOKE,
            ] {
                checks.push(DoctorCheck::passed(
                    checkpoint,
                    label_for(checkpoint),
                    detail.clone(),
                ));
            }
        }
        Err(error) => {
            for checkpoint in [
                checkpoints::TOOL_CALL_PARSE,
                checkpoints::TOOL_EXECUTION_LOOP,
                checkpoints::TOOL_RESULT_FOLLOWUP,
                checkpoints::REAL_JCODE_TOOL_SMOKE,
            ] {
                checks.push(DoctorCheck::failed(
                    checkpoint,
                    label_for(checkpoint),
                    format_error_chain(&error),
                ));
            }
        }
    }

    // Reasoning capability (observe-only; never gates readiness).
    push_reasoning_check(
        run_live_antigravity_native_reasoning_smoke(selected).await,
        checks,
        spend,
    );
}
