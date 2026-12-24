// Purpose: Write login material and competing profiles, and check the active runtime profile.
// Invariants: Only synthetic keys are written, and only into the test home.
// Outbound module/file tree:
// tests/provider_matrix/profile_fixtures.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── src/lib.rs
// └── tests/provider_matrix/test_env.rs
use super::test_env::TestEnv;
use anyhow::Result;
use jcode::auth::{AuthStatus, muse};
use jcode::provider::Provider;
use jcode::provider_catalog::{
    LoginProviderDescriptor, LoginProviderTarget, OpenAiCompatibleProfile,
    openai_compatible_profiles, resolve_openai_compatible_profile,
};

#[derive(Debug, Clone, Copy)]
pub(super) enum CompetingCompatibleState {
    None,
    OtherSavedFiles,
    OtherSavedFilesAndConfigDefault,
}

pub(super) fn openai_compatible_login_providers(
    providers: impl IntoIterator<Item = LoginProviderDescriptor>,
) -> Vec<LoginProviderDescriptor> {
    providers
        .into_iter()
        .filter(|provider| matches!(provider.target, LoginProviderTarget::OpenAiCompatible(_)))
        .collect()
}

pub(super) fn non_compatible_login_providers(
    providers: impl IntoIterator<Item = LoginProviderDescriptor>,
) -> Vec<LoginProviderDescriptor> {
    providers
        .into_iter()
        .filter(|provider| {
            !matches!(
                provider.target,
                LoginProviderTarget::OpenAiCompatible(_)
                    | LoginProviderTarget::AutoImport
                    | LoginProviderTarget::Google
            )
        })
        .collect()
}

pub(super) fn login_provider_profile(provider: LoginProviderDescriptor) -> OpenAiCompatibleProfile {
    match provider.target {
        LoginProviderTarget::OpenAiCompatible(profile) => profile,
        _ => panic!("{} is not an OpenAI-compatible login provider", provider.id),
    }
}

fn write_profile_api_key_file(
    env: &TestEnv,
    profile: OpenAiCompatibleProfile,
    value: &str,
) -> Result<()> {
    let resolved = resolve_openai_compatible_profile(profile);
    let path = env.config_dir().join(&resolved.env_file);
    std::fs::create_dir_all(env.config_dir())?;
    std::fs::write(&path, format!("{}={value}\n", resolved.api_key_env))?;
    jcode::env::remove_var(&resolved.api_key_env);
    AuthStatus::invalidate_cache();
    Ok(())
}

pub(super) fn write_profile_login_material(
    env: &TestEnv,
    profile: OpenAiCompatibleProfile,
    label: &str,
) -> Result<()> {
    let resolved = resolve_openai_compatible_profile(profile);
    if resolved.id == "muse-subscription" {
        // Native Muse login reads its JSON credential store, not a profile env file.
        jcode::env::set_var(muse::EXPERIMENTAL_ENV_VAR, "1");
        muse::save_credentials(&muse::MuseCredentials {
            api_key: format!("sk-{label}-{}", resolved.id),
            access_token: format!("dca:{label}-test-grant"),
            base_url: muse::EXPECTED_API_BASE_URL.to_string(),
            user_email: None,
            user_full_name: None,
            is_subs_active: true,
            minted_at_ms: chrono::Utc::now().timestamp_millis(),
            subs_usage: None,
        })?;
    } else if resolved.requires_api_key {
        write_profile_api_key_file(env, profile, &format!("sk-{label}-{}", resolved.id))?;
    }
    Ok(())
}

fn competing_remote_profiles(selected: OpenAiCompatibleProfile) -> Vec<OpenAiCompatibleProfile> {
    openai_compatible_profiles()
        .iter()
        .copied()
        .filter(|profile| profile.id != selected.id)
        .filter(|profile| resolve_openai_compatible_profile(*profile).requires_api_key)
        .take(2)
        .collect()
}

pub(super) fn apply_competing_compatible_state(
    env: &TestEnv,
    selected: OpenAiCompatibleProfile,
    state: CompetingCompatibleState,
) -> Result<()> {
    match state {
        CompetingCompatibleState::None => {}
        CompetingCompatibleState::OtherSavedFiles
        | CompetingCompatibleState::OtherSavedFilesAndConfigDefault => {
            let competitors = competing_remote_profiles(selected);
            assert!(
                !competitors.is_empty(),
                "provider catalog should have at least one competitor for {}",
                selected.id
            );
            for (index, competitor) in competitors.iter().copied().enumerate() {
                write_profile_api_key_file(
                    env,
                    competitor,
                    &format!("sk-competing-{index}-{}", competitor.id),
                )?;
            }
            if matches!(
                state,
                CompetingCompatibleState::OtherSavedFilesAndConfigDefault
            ) {
                let default_provider = competitors[0].id;
                std::fs::write(
                    env.config_file(),
                    format!("[provider]\ndefault_provider = \"{default_provider}\"\n"),
                )?;
                jcode::config::invalidate_config_cache();
            }
        }
    }
    AuthStatus::invalidate_cache();
    Ok(())
}

pub(super) fn assert_runtime_profile_env(profile: OpenAiCompatibleProfile, context: &str) {
    let resolved = resolve_openai_compatible_profile(profile);
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
        Some(resolved.api_base.as_str()),
        "runtime api base mismatch for {context}"
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some(resolved.api_key_env.as_str()),
        "runtime api key env mismatch for {context}"
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ENV_FILE").ok().as_deref(),
        Some(resolved.env_file.as_str()),
        "runtime env file mismatch for {context}"
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE")
            .ok()
            .as_deref(),
        Some(resolved.id.as_str()),
        "runtime cache namespace mismatch for {context}"
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ALLOW_NO_AUTH")
            .ok()
            .as_deref(),
        (!resolved.requires_api_key).then_some("1"),
        "runtime no-auth flag mismatch for {context}"
    );
}

pub(super) fn assert_no_compatible_runtime_profile_env(context: &str) {
    for key in [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
    ] {
        assert!(
            jcode_env::var_os(key).is_none(),
            "{key} should be cleared for {context}; value={:?}",
            jcode_env::var_os(key)
        );
    }
}

pub(super) fn assert_no_active_compatible_profile_lock(context: &str) {
    for key in [
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
    ] {
        assert!(
            jcode_env::var_os(key).is_none(),
            "{key} should not stay locked for {context}; value={:?}",
            jcode_env::var_os(key)
        );
    }
}

pub(super) fn seed_non_compatible_auto_auth(provider: LoginProviderDescriptor) -> bool {
    match provider.target {
        LoginProviderTarget::Claude => {
            jcode::env::set_var("ANTHROPIC_API_KEY", "test-anthropic-key");
            true
        }
        LoginProviderTarget::OpenAiApiKey => {
            jcode::env::set_var("OPENAI_API_KEY", "sk-test-openai-key");
            true
        }
        LoginProviderTarget::OpenRouter => {
            jcode::env::set_var("OPENROUTER_API_KEY", "sk-test-openrouter-key");
            true
        }
        LoginProviderTarget::Copilot => {
            jcode::env::set_var("COPILOT_GITHUB_TOKEN", "gho_test-copilot-token");
            true
        }
        LoginProviderTarget::Cursor => {
            jcode::env::set_var("CURSOR_API_KEY", "sk-test-cursor-key");
            true
        }
        _ => false,
    }
}

pub(super) fn assert_model_picker_has_profile_route(
    provider: &dyn Provider,
    profile: OpenAiCompatibleProfile,
    context: &str,
) {
    let resolved = resolve_openai_compatible_profile(profile);
    let expected_api_method = format!("openai-compatible:{}", resolved.id);
    let routes = provider.model_routes();
    assert!(
        routes.iter().any(|route| {
            route.available
                && route.api_method == expected_api_method
                && !route.model.trim().is_empty()
        }),
        "model picker missing selected compatible provider route for {context}; expected_api_method={expected_api_method}, routes={routes:?}"
    );
}
