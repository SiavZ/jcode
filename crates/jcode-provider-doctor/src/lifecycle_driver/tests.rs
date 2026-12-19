// Purpose: Prepare sandbox failure assertions and opt-in verification evidence for the provider matrices.
// Invariants: Separate secrets from event metadata and exclude unexecuted stages from covered capabilities.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_opencode.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_target.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/matrix.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/rejection.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver_result_assertions.rs
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_opencode.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_target.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/matrix.rs
// └── crates/jcode-provider-doctor/src/lifecycle_driver/tests/rejection.rs
use super::*;

#[test]
fn borrowed_lifecycle_evidence_matches_legacy_and_retains_sources() {
    let mut source = "fixture-only auth source 🦀".to_string();
    let mut location = Some("sandbox/credentials".to_string());
    let mut picker = PickerSnapshot {
        selected_model: Some("future-model".to_string()),
        provider_entries: vec!["future-model".to_string(), "alternate".to_string()],
        switch_target: None,
        switch_request: Some("fixture:alternate".to_string()),
        switch_route_provider: None,
        switch_route_api_method: None,
    };
    let legacy = serde_json::json!({
        "source": source.clone(),
        "credential_location": location.clone(),
        "selected_model": picker.selected_model.clone(),
        "provider_entries": picker.provider_entries.clone(),
        "switch_request": picker.switch_request.clone(),
        "switch_route_api_method": picker.switch_route_api_method.clone(),
    });
    let evidence = serde_json::json!({
        "source": source,
        "credential_location": location,
        "selected_model": picker.selected_model,
        "provider_entries": picker.provider_entries,
        "switch_request": picker.switch_request,
        "switch_route_api_method": picker.switch_route_api_method,
    });
    assert_eq!(evidence, legacy);
    assert_eq!(
        serde_json::to_vec(&evidence).unwrap(),
        serde_json::to_vec(&legacy).unwrap()
    );
    assert_eq!(source, legacy["source"]);
    assert_eq!(location.as_deref(), legacy["credential_location"].as_str());
    assert_eq!(picker.provider_entries.len(), 2);
    source.clear();
    location = None;
    picker.provider_entries.clear();
    picker.selected_model = None;
    picker.switch_request = None;
    picker.switch_route_api_method = Some("changed".to_string());
    assert!(source.is_empty() && location.is_none() && picker.provider_entries.is_empty());
    assert_eq!(evidence, legacy);
}

/// True when an OpenAI-compatible profile id is intentionally remapped onto a
/// native runtime (e.g. `anthropic-api` -> `claude-api`, `openai-api`) instead
/// of the generic `openai-compatible:<id>` route. Such profiles exist so
/// `provider-doctor` can drive the native Anthropic/OpenAI API-key surfaces,
/// but they fail the generic openai-compatible lifecycle contracts by design,
/// so the generic matrices skip them.
fn is_native_routed_compat_profile(
    profile: &jcode_base::provider_catalog::OpenAiCompatibleProfile,
) -> bool {
    jcode_base::auth::lifecycle::normalized_auth_provider_id(Some(profile.id))
        .is_some_and(|canonical| canonical != profile.id)
}

fn env_truthy(key: &str) -> bool {
    jcode_env::var(key)
        .ok()
        .map(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
        })
        .unwrap_or(false)
}

struct LiveTestApiKey {
    secret: String,
    auth: jcode_base::live_tests::LiveVerificationAuth,
}

fn live_cerebras_api_key() -> Option<LiveTestApiKey> {
    jcode_env::var("JCODE_AUTH_LIFECYCLE_CEREBRAS_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|secret| LiveTestApiKey {
            auth: jcode_base::live_tests::LiveVerificationAuth::from_secret(
                "env:JCODE_AUTH_LIFECYCLE_CEREBRAS_API_KEY",
                Some("JCODE_AUTH_LIFECYCLE_CEREBRAS_API_KEY"),
                &secret,
            ),
            secret,
        })
}

fn live_opencode_zen_api_key() -> Option<LiveTestApiKey> {
    if let Some(secret) = jcode_env::var("JCODE_AUTH_LIFECYCLE_OPENCODE_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        return Some(LiveTestApiKey {
            auth: jcode_base::live_tests::LiveVerificationAuth::from_secret(
                "env:JCODE_AUTH_LIFECYCLE_OPENCODE_API_KEY",
                Some("JCODE_AUTH_LIFECYCLE_OPENCODE_API_KEY"),
                &secret,
            ),
            secret,
        });
    }

    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(
        jcode_base::provider_catalog::OPENCODE_PROFILE,
    );
    jcode_base::provider_catalog::load_api_key_from_env_or_config(
        &resolved.api_key_env,
        &resolved.env_file,
    )
    .map(|secret| LiveTestApiKey {
        auth: jcode_base::live_tests::LiveVerificationAuth::from_secret(
            format!("{} via {}", resolved.api_key_env, resolved.env_file),
            Some(resolved.api_key_env.clone()),
            &secret,
        ),
        secret,
    })
}

fn live_openai_compatible_api_key(profile: OpenAiCompatibleProfile) -> Option<LiveTestApiKey> {
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    jcode_base::provider_catalog::load_api_key_from_env_or_config(
        &resolved.api_key_env,
        &resolved.env_file,
    )
    .map(|secret| LiveTestApiKey {
        auth: jcode_base::live_tests::LiveVerificationAuth::from_secret(
            format!("{} via {}", resolved.api_key_env, resolved.env_file),
            Some(resolved.api_key_env.clone()),
            &secret,
        ),
        secret,
    })
}

fn live_event<I, S>(
    test_name: &str,
    profile: OpenAiCompatibleProfile,
    auth: jcode_base::live_tests::LiveVerificationAuth,
    model: Option<&str>,
    capabilities: I,
    result: jcode_base::live_tests::LiveVerificationResult,
) -> jcode_base::live_tests::LiveVerificationEvent
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    let mut event = jcode_base::live_tests::LiveVerificationEvent::new(
        test_name,
        resolved.id,
        resolved.display_name,
        auth,
        result,
    )
    .with_endpoint(resolved.api_base)
    .with_capabilities(capabilities)
    .with_standard_end_to_end_checkpoints()
    .with_metadata(
        "cost_policy",
        serde_json::json!("env_gated_may_spend_balance"),
    );
    if let Some(model) = model {
        event = event.with_model(model);
    }
    event
}

fn append_live_event(event: &jcode_base::live_tests::LiveVerificationEvent) {
    let event = event.clone().with_not_run_for_missing_expected_checkpoints(
        "checkpoint not exercised by this live test invocation",
    );
    let paths = jcode_base::live_tests::append_event(&event)
        .expect("append live verification evidence ledger");
    eprintln!(
        "live verification recorded: events={} coverage={} user_ready={} gaps={:?}",
        paths.events.display(),
        paths.coverage.display(),
        event.user_ready(),
        event.readiness_gaps()
    );
}

fn cost_quota_safety_stage(spend_enabled: bool) -> jcode_base::live_tests::LiveVerificationStage {
    jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::COST_QUOTA_SAFETY,
    )
    .with_evidence("live_tests_env_gated", serde_json::json!(true))
    .with_evidence("spend_enabled", serde_json::json!(spend_enabled))
    .with_evidence("auth_secret_logged", serde_json::json!(false))
    .with_evidence(
        "usage_cost_recorded_when_available",
        serde_json::json!(true),
    )
}

fn covered_stage_names(stages: &[jcode_base::live_tests::LiveVerificationStage]) -> Vec<String> {
    stages
        .iter()
        .filter(|stage| stage.status != jcode_base::live_tests::LiveVerificationStageStatus::NotRun)
        .map(|stage| stage.name.clone())
        .collect()
}

fn stale_openai_route(model: &str) -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: "OpenAI".to_string(),
        api_method: "openai".to_string(),
        available: true,
        detail: "stale route".to_string(),
        usage: None,
        cheapness: None,
    }
}

fn assert_rejected_success(
    spec: &AuthLifecycleSpec,
    result: AuthLifecycleResult,
    scenario: &str,
    expected_message: &str,
) {
    let panic = std::panic::catch_unwind(|| result.assert_success(spec))
        .expect_err("degraded state must not satisfy happy auth lifecycle");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    assert!(
        message.contains(expected_message),
        "unexpected assertion for {scenario}: expected `{expected_message}` in:\n{message}"
    );
}

mod cerebras;
mod live_cerebras;
mod live_opencode;
mod live_target;
mod matrix;
mod rejection;
