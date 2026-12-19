// Purpose: Check Claude subscription identity, live model selection and native OAuth switch routing.
// Invariants: Pin credential mode for authenticated tiers and reserve billable probes for the full tier.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/checks.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/report.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/wiring.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/provider_e2e/claude.rs
// └── crates/jcode-provider-doctor/src/provider_e2e.rs
use super::checks::*;
use super::report::*;
use super::wiring::{WiringContract, run_wiring_checks_for_contract};
use crate::live_provider_probes::{
    run_live_claude_native_reasoning_smoke, run_live_claude_native_smoke,
    run_live_claude_native_stream_smoke, run_live_claude_native_tool_smoke,
};
use jcode_base::live_tests::{LiveVerificationAuth, checkpoints};

/// The wiring contract for the native Claude (OAuth/subscription) provider.
///
/// `claude` activates the native Claude runtime and routes through the
/// `claude-oauth:` model-switch prefix; its live-catalog routes carry the
/// `claude-oauth` api_method and the `Anthropic` provider label.
fn native_claude_wiring_contract() -> WiringContract {
    WiringContract {
        api_method: "claude-oauth".to_string(),
        route_provider: "Anthropic".to_string(),
        expected_runtime: "claude",
        expected_namespace: None,
        switch_prefix: "claude-oauth:".to_string(),
    }
}

/// Pick the cheapest sensible Claude model from a catalog for a smoke run.
///
/// Prefers Haiku, then Sonnet, then Opus (cheapest to priciest). Variants with
/// extended context windows (e.g. `[1m]`) are skipped in favor of the base id to
/// avoid the long-context surcharge. Returns `None` if no Claude tier matches,
/// letting the caller fall back to the runtime default.
fn cheapest_catalog_model(catalog_models: &[String]) -> Option<String> {
    let base_only = |m: &&String| !m.contains('[');
    for tier in ["haiku", "sonnet", "opus"] {
        if let Some(model) = catalog_models
            .iter()
            .filter(base_only)
            .find(|m| m.to_ascii_lowercase().contains(tier))
        {
            return Some(model.clone());
        }
    }
    None
}

/// Run the strict provider/model diagnostic for the **native Claude** provider.
///
/// This is the native-runtime counterpart to [`super::run_provider_e2e`]: instead of
/// driving an OpenAI-compatible HTTP shim, it exercises the production
/// [`jcode_provider_anthropic_runtime::AnthropicProvider`] runtime end to end (OAuth/API-key resolution, the live
/// `GET /v1/models` catalog, the Claude Code OAuth preflight, request shaping,
/// SSE→`StreamEvent` translation, and tool-call round-trips). It records the
/// same 11 strict checkpoints so the coverage ledger can promote `claude` to
/// READY exactly like a doctor-drivable provider.
///
/// `provider_id` is the auth provider id under test (`claude`/`anthropic`).
pub async fn run_claude_native_e2e(
    provider_id: &str,
    requested_model: Option<&str>,
    tier: DoctorTier,
) -> anyhow::Result<DoctorReport> {
    use jcode_base::provider::Provider;
    use jcode_provider_anthropic_runtime::AnthropicProvider;

    let normalized = jcode_base::auth::lifecycle::normalized_auth_provider_id(Some(provider_id))
        .unwrap_or("claude");
    let provider_label = jcode_base::auth::lifecycle::provider_display_label(Some(normalized))
        .unwrap_or_else(|| "Anthropic/Claude".to_string());
    let provider_id = normalized.to_string();
    let mut checks: Vec<DoctorCheck> = Vec::new();

    // Resolve the credential through the production runtime so the doctor sees
    // exactly what the agent would. We never log or surface the token itself.
    //
    // The `claude` login provider is specifically the OAuth/subscription path,
    // so pin OAuth mode before resolving: otherwise a self-dev session with
    // `JCODE_RUNTIME_PROVIDER=claude-api` would silently test the API-key path
    // and mislabel the credential. Pinning also points any provider instances
    // the probes build afterwards at the same OAuth path.
    let provider_runtime = AnthropicProvider::new();
    let want_oauth = true;
    if tier.requires_api_key()
        && let Err(error) = provider_runtime.pin_credential_mode_for_doctor(want_oauth)
    {
        checks.push(DoctorCheck::failed(
            checkpoints::AUTH_CREDENTIAL_LOADED,
            label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
            format!(
                "could not select the Claude OAuth credential path: {error}. \
                 Run `jcode login --provider claude` to mint a fresh OAuth token."
            ),
        ));
        return Ok(finish_report(
            provider_id,
            provider_label,
            requested_model.unwrap_or("").to_string(),
            tier,
            checks,
            DoctorSpend::default(),
            native_claude_auth(want_oauth),
        ));
    }
    let credential_is_oauth = if tier.requires_api_key() {
        match provider_runtime.resolve_access_token_for_doctor().await {
            Ok((token, is_oauth)) if !token.trim().is_empty() => {
                let kind = if is_oauth {
                    "OAuth (subscription)"
                } else {
                    "API key"
                };
                checks.push(DoctorCheck::passed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    format!("Resolved Claude {kind} credential"),
                ));
                Some(is_oauth)
            }
            Ok(_) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    "resolved an empty Claude access token".to_string(),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_claude_auth(false),
                ));
            }
            Err(error) => {
                checks.push(DoctorCheck::failed(
                    checkpoints::AUTH_CREDENTIAL_LOADED,
                    label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
                    format!(
                        "could not resolve a Claude credential: {error}. \
                         Run `jcode login --provider claude` to mint a fresh OAuth token."
                    ),
                ));
                return Ok(finish_report(
                    provider_id,
                    provider_label,
                    requested_model.unwrap_or("").to_string(),
                    tier,
                    checks,
                    DoctorSpend::default(),
                    native_claude_auth(false),
                ));
            }
        }
    } else {
        checks.push(DoctorCheck::skipped(
            checkpoints::AUTH_CREDENTIAL_LOADED,
            label_for(checkpoints::AUTH_CREDENTIAL_LOADED),
            "offline tier: no credential required".to_string(),
        ));
        None
    };
    let is_oauth = credential_is_oauth.unwrap_or(false);

    // --- Stage 2: live model catalog (or synthetic for offline) ---
    let catalog_models: Vec<String> = if tier.requires_api_key() {
        match provider_runtime.fetch_live_model_ids_for_doctor().await {
            Ok(models) if !models.is_empty() => {
                checks.push(DoctorCheck::passed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format!("{} live model(s) returned", models.len()),
                ));
                models
            }
            Ok(_) => {
                // Endpoint worked but returned nothing usable; fall back to the
                // known model ids so wiring checks can still run, and record the
                // catalog endpoint as passed (it answered) but note the fallback.
                let fallback = jcode_base::provider::known_anthropic_model_ids();
                checks.push(DoctorCheck::passed(
                    checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
                    label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
                    format!(
                        "live catalog empty; using {} known model id(s)",
                        fallback.len()
                    ),
                ));
                fallback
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
                    native_claude_auth(is_oauth),
                ));
            }
        }
    } else {
        checks.push(DoctorCheck::skipped(
            checkpoints::MODEL_CATALOG_LIVE_ENDPOINT,
            label_for(checkpoints::MODEL_CATALOG_LIVE_ENDPOINT),
            "offline tier: using known Claude model ids (no network)".to_string(),
        ));
        jcode_base::provider::known_anthropic_model_ids()
    };

    // Pick the model under test. When the caller does not request a specific
    // model, prefer the cheapest available Claude tier (Haiku) so the live smoke
    // run spends as little balance as possible; fall back to the runtime default
    // and finally to whatever the catalog offers.
    let default_model = provider_runtime.model();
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
                    native_claude_auth(is_oauth),
                ));
            }
            model.to_string()
        }
        None => cheapest_catalog_model(&catalog_models)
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
        &native_claude_wiring_contract(),
        &selected,
        &catalog_models,
        &mut checks,
    );

    // --- Stage 4: API-dependent checkpoints (live native runtime) ---
    let mut spend = DoctorSpend::default();
    if tier == DoctorTier::Full {
        run_native_claude_api_checks(&selected, &mut checks, &mut spend).await;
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
        native_claude_auth(is_oauth),
    ))
}

/// Credential descriptor for the native Claude doctor. We never persist the
/// token; this records the credential *source* (OAuth vs API key) for the
/// ledger without a secret fingerprint, since OAuth tokens rotate.
fn native_claude_auth(is_oauth: bool) -> LiveVerificationAuth {
    let source = if is_oauth {
        "Claude OAuth (subscription) via auth.json"
    } else {
        "Claude API key (ANTHROPIC_API_KEY)"
    };
    let env_key = if is_oauth {
        None
    } else {
        Some("ANTHROPIC_API_KEY")
    };
    LiveVerificationAuth::non_secret(source, env_key)
}

/// Drive the three live native-Claude probes and fold their results into the
/// six API-dependent checkpoints, mirroring `run_full_api_checks`.
async fn run_native_claude_api_checks(
    selected: &str,
    checks: &mut Vec<DoctorCheck>,
    spend: &mut DoctorSpend,
) {
    // Non-streaming completion.
    match run_live_claude_native_smoke(selected).await {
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
    match run_live_claude_native_stream_smoke(selected).await {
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
    match run_live_claude_native_tool_smoke(selected).await {
        Ok(stage) => {
            spend.accumulate(stage.evidence.get("usage"), stage.evidence.get("cost"));
            for checkpoint in [
                checkpoints::TOOL_CALL_PARSE,
                checkpoints::TOOL_EXECUTION_LOOP,
                checkpoints::TOOL_RESULT_FOLLOWUP,
                checkpoints::REAL_JCODE_TOOL_SMOKE,
            ] {
                checks.push(DoctorCheck::passed(
                    checkpoint,
                    label_for(checkpoint),
                    "tool call parsed and executed".to_string(),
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
        run_live_claude_native_reasoning_smoke(selected).await,
        checks,
        spend,
    );
}
