// Purpose: Exercise fresh login, remote paste, environment paths and stale catalog failures.
// Invariants: Use the auth sandbox and require the selected route and visible transcript to agree with the activated profile.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/lifecycle_driver/tests/cerebras.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// └── crates/jcode-provider-doctor/src/lifecycle_driver_result_assertions.rs
use super::*;

#[test]
fn cerebras_remote_tui_paste_key_fixture_covers_catalog_picker_and_switch() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);

    let result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");

    result.assert_success(&spec);
    assert!(result.transcript_text().contains("**Cerebras API Key**"));
    assert!(
        result
            .transcript_text()
            .contains("**Cerebras API key saved.**")
    );
    assert_eq!(
        result.picker.selected_model.as_deref(),
        Some("qwen-3-235b-a22b-instruct-2507")
    );
    assert_eq!(result.picker.switch_target.as_deref(), Some("llama3.1-8b"));
    assert_eq!(
        result.picker.switch_request.as_deref(),
        Some("cerebras:llama3.1-8b")
    );
}

#[test]
fn cerebras_state_space_catches_stale_openai_catalog_after_auth() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let mut spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    spec.catalog_models_after_auth.clear();
    spec.selected_model_override = Some("gpt-5.5".to_string());

    let mut result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");
    result.catalog_routes = vec![stale_openai_route("gpt-5.5")];
    result.catalog_report = validate_catalog_invariants(
        &result.activation,
        result.picker.selected_model.as_deref(),
        &result.catalog_routes,
    );
    result.picker = PickerSnapshot::build(
        &spec,
        &result.activation,
        result.picker.selected_model.as_deref(),
        &result.catalog_routes,
    );

    assert!(!result.catalog_report.ok());
    let failure = result.failure_report(&spec);
    assert!(failure.contains("Expected selectable Cerebras model routes"));
    assert!(failure.contains("Selected model: `gpt-5.5`"));
    assert!(failure.contains("OpenAI"));
}

#[test]
fn auth_lifecycle_failure_contracts_reject_degraded_success_states() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    let success = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");

    let mut invalid_key = success.clone();
    invalid_key.transcript.push(
        "**Login: Cerebras failed**\n\nInvalid API key. No model catalog was activated."
            .to_string(),
    );
    assert_rejected_success(&spec, invalid_key, "invalid api key", "failed");

    let mut network_failure = success.clone();
    network_failure.transcript = vec![
        format!("**{} API key saved.**", spec.provider_label),
        "**Auth Change Received**\n\nThe server is reloading provider credentials.".to_string(),
        "**Model Discovery Still Updating**\n\nCould not fetch the live catalog yet; waiting for server refresh."
            .to_string(),
    ];
    assert_rejected_success(
        &spec,
        network_failure,
        "network catalog failure pending state",
        "Model Discovery Still Updating",
    );

    let mut empty_catalog = success.clone();
    empty_catalog.catalog_routes.clear();
    empty_catalog.catalog_report = validate_catalog_invariants(
        &empty_catalog.activation,
        empty_catalog.picker.selected_model.as_deref(),
        &empty_catalog.catalog_routes,
    );
    empty_catalog.picker = PickerSnapshot::build(
        &spec,
        &empty_catalog.activation,
        empty_catalog.picker.selected_model.as_deref(),
        &empty_catalog.catalog_routes,
    );
    assert_rejected_success(&spec, empty_catalog, "empty catalog", "catalog invariant");

    let mut wrong_profile = success.clone();
    for route in &mut wrong_profile.catalog_routes {
        route.api_method = "openai-compatible:other-provider".to_string();
        route.detail = "wrong profile live-catalog route".to_string();
    }
    wrong_profile.catalog_report = validate_catalog_invariants(
        &wrong_profile.activation,
        wrong_profile.picker.selected_model.as_deref(),
        &wrong_profile.catalog_routes,
    );
    wrong_profile.picker = PickerSnapshot::build(
        &spec,
        &wrong_profile.activation,
        wrong_profile.picker.selected_model.as_deref(),
        &wrong_profile.catalog_routes,
    );
    assert_rejected_success(
        &spec,
        wrong_profile,
        "wrong provider profile catalog",
        "catalog invariant",
    );

    let mut stale_cached_catalog = success.clone();
    stale_cached_catalog.catalog_routes = vec![stale_openai_route("gpt-5.5")];
    stale_cached_catalog.catalog_report = validate_catalog_invariants(
        &stale_cached_catalog.activation,
        Some("gpt-5.5"),
        &stale_cached_catalog.catalog_routes,
    );
    stale_cached_catalog.picker = PickerSnapshot::build(
        &spec,
        &stale_cached_catalog.activation,
        Some("gpt-5.5"),
        &stale_cached_catalog.catalog_routes,
    );
    assert_rejected_success(
        &spec,
        stale_cached_catalog,
        "stale cached OpenAI catalog",
        "catalog invariant",
    );
}

#[test]
fn cerebras_env_file_and_process_env_paths_share_same_lifecycle_invariants() {
    for auth_path in [
        AuthLifecycleAuthPath::TuiPasteApiKey,
        AuthLifecycleAuthPath::CliLogin,
        AuthLifecycleAuthPath::EnvFilePreseeded,
        AuthLifecycleAuthPath::ProcessEnvPreseeded,
    ] {
        let driver = AuthLifecycleDriver::new().expect("driver");
        let spec = AuthLifecycleSpec::cerebras_fixture(auth_path);

        let result = driver
            .run_openai_compatible_fixture(&spec)
            .expect("lifecycle result");

        result.assert_success(&spec);
        if auth_path.shows_paste_prompt() {
            assert!(result.transcript_text().contains("**Cerebras API Key**"));
        } else {
            assert!(
                result
                    .transcript_text()
                    .contains("**Cerebras credentials detected.**")
            );
        }
    }
}

#[test]
fn fresh_start_sandbox_is_unconfigured_then_tui_key_lifecycle_configures_provider() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::TuiPasteApiKey);
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(spec.profile);
    let env_file = driver.sandbox.env_file_path(&resolved.env_file);
    let provider = jcode_base::provider_catalog::resolve_login_provider(spec.provider_id)
        .expect("Cerebras login provider descriptor");

    assert!(
        !env_file.exists(),
        "fresh sandbox should not start with a provider env file: {}",
        env_file.display()
    );
    assert_eq!(
        jcode_base::provider_catalog::load_api_key_from_env_or_config(
            &resolved.api_key_env,
            &resolved.env_file,
        ),
        None,
        "fresh sandbox should not inherit credentials from the developer machine"
    );
    assert!(
        !jcode_base::provider_catalog::openai_compatible_profile_is_configured(spec.profile),
        "fresh sandbox should report the provider as unconfigured before setup"
    );
    jcode_base::auth::AuthStatus::invalidate_cache();
    assert_eq!(
        jcode_base::auth::AuthStatus::check_fast().state_for_provider(provider),
        jcode_base::auth::AuthState::NotConfigured
    );

    let result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("fresh-start TUI paste-key lifecycle");

    result.assert_success(&spec);
    assert!(
        env_file.exists(),
        "TUI paste-key lifecycle should create env file"
    );
    assert_eq!(
        jcode_base::provider_catalog::load_api_key_from_env_or_config(
            &resolved.api_key_env,
            &resolved.env_file,
        )
        .as_deref(),
        Some(spec.api_key.as_str())
    );
    assert!(
        result
            .transcript_text()
            .contains("**Cerebras API key saved.**"),
        "fresh-start lifecycle should show the user that the key was saved: {}",
        result.transcript_text()
    );
    jcode_base::auth::AuthStatus::invalidate_cache();
    assert_eq!(
        jcode_base::auth::AuthStatus::check_fast().state_for_provider(provider),
        jcode_base::auth::AuthState::Available
    );
}
