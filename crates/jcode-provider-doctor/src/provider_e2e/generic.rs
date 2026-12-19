// Purpose: Run credential, catalog, routing and optional live checks for the selected native kind.
// Invariants: Reject missing live models before probing and set the requested runtime model before full checks.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/generic.rs
// └── crates/jcode-provider-doctor/src/provider_e2e.rs
use super::checks::*;
use super::providers::NativeProviderKind;
use super::report::*;
use super::wiring::run_wiring_checks_for_contract;
use crate::live_provider_probes::{
    run_live_native_provider_reasoning_smoke, run_live_native_provider_smoke,
    run_live_native_provider_stream_smoke, run_live_native_provider_tool_smoke,
};
use jcode_base::live_tests::{LiveVerificationAuth, checkpoints};

/// Run the strict provider/model diagnostic for a generic native-runtime
/// provider (OpenAI, Gemini, Cursor, Copilot, Bedrock).
///
/// Drives the production runtime end to end: credential resolution, the live
/// model catalog (via the runtime's own `prefetch_models`), the shared
/// auth-lifecycle wiring checks, and (on the full tier) live non-streaming,
/// streaming, and tool-call probes through the exact code path a real session
/// uses. Records the same strict checkpoints so the coverage ledger can promote
/// the provider to READY.
pub async fn run_generic_native_e2e(
    kind: NativeProviderKind,
    requested_model: Option<&str>,
    tier: DoctorTier,
) -> anyhow::Result<DoctorReport> {
    let spec = kind.spec();
    let provider_id = spec.provider_id.to_string();
    let provider_label = spec.label.to_string();
    let auth = || LiveVerificationAuth::non_secret(spec.auth_source, spec.auth_env_key);
    let mut checks: Vec<DoctorCheck> = Vec::new();

    // --- Stage 1: credential resolution ---
    if tier.requires_api_key() {
        match kind.resolve_credential().await {
            Ok(detail) => checks.push(DoctorCheck::passed(
                checkpoints::AUTH_CREDENTIAL_LOADED,
                label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                detail,
            )),
            Err(error) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    format!("{error}. Run `{}` to sign in.", spec.login_hint),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    auth(),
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

    // Build the production runtime (cheap; no blocking network in any ctor).
    let runtime = match kind.build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => {
            checks.push(DoctorCheck::failed(
                checkpoints::AUTH_CREDENTIAL_LOADED,
                label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                format!("could not construct the {} runtime: {error}", spec.label),
            ));
            return Ok(finish_report(
                provider_id,
                provider_label,
                requested_model.unwrap_or("").to_string(),
                tier,
                checks,
                DoctorSpend::default(),
                auth(),
            ));
        }
    };

    // --- Stage 2: live model catalog (or static for offline) ---
    let catalog_models: Vec<String> = if tier.requires_api_key() {
        match runtime.prefetch_models().await {
            Ok(()) => {
                let models = runtime.available_models_display();
                if models.is_empty() {
                    checks.push(DoctorCheck::failed(
                        checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                        label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                        format!("live {} catalog returned no models", spec.label),
                    ));
                    return Ok(finish_report(
                        provider_id,
                        provider_label,
                        requested_model.unwrap_or("").to_string(),
                        tier,
                        checks,
                        DoctorSpend::default(),
                        auth(),
                    ));
                }
                checks.push(DoctorCheck::passed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format!("{} live model(s) available", models.len()),
                ));
                models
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
                    auth(),
                ));
            }
        }
    } else {
        checks.push(DoctorCheck::skipped(
            checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
            label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
            format!(
                "offline tier: using known {} model ids (no network)",
                spec.label
            ),
        ));
        runtime.available_models_display()
    };

    // Pick the model under test.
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
                    auth(),
                ));
            }
            model.to_string()
        }
        None => kind
            .cheapest_model(&catalog_models)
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
        spec.provider_id,
        &spec.contract,
        &selected,
        &catalog_models,
        &mut checks,
    );

    // --- Stage 4: API-dependent checkpoints (live native runtime) ---
    let mut spend = DoctorSpend::default();
    if tier == DoctorTier::Full {
        // Pin the model before running the live probes so the runtime uses it.
        if let Err(error) = runtime.set_model(&selected) {
            for checkpoint in API_DEPENDENT_CHECKPOINTS {
                checks.push(DoctorCheck::failed(
                    checkpoint,
                    label_for(checkpoint),
                    format!("could not select model `{selected}`: {error}"),
                ));
            }
        } else {
            run_generic_native_api_checks(
                runtime.as_ref(),
                &selected,
                spec.label,
                &mut checks,
                &mut spend,
            )
            .await;
        }
    } else {
        for checkpoint in API_DEPENDENT_CHECKPOINTS {
            checks.push(DoctorCheck::skipped(
                checkpoint,
                label_for(checkpoint),
                format!(
                    "{} tier: requires --tier full (spends balance)",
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
        auth(),
    ))
}

/// Drive the three generic live native probes and fold their results into the
/// six API-dependent checkpoints, mirroring `run_native_claude_api_checks`.
async fn run_generic_native_api_checks(
    provider: &dyn jcode_base::provider::Provider,
    selected: &str,
    label: &str,
    checks: &mut Vec<DoctorCheck>,
    spend: &mut DoctorSpend,
) {
    // Non-streaming completion.
    match run_live_native_provider_smoke(provider, selected, label).await {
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
    match run_live_native_provider_stream_smoke(provider, selected, label).await {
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
    match run_live_native_provider_tool_smoke(provider, selected, label).await {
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
        run_live_native_provider_reasoning_smoke(provider, selected, label).await,
        checks,
        spend,
    );
}
