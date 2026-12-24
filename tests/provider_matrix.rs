// Purpose: Test account switching and that environment, file and custom credentials activate the right provider runtime.
// Invariants: The recursion limit matches src/lib.rs. No test uses a real key or the network.
// Outbound module/file tree:
// tests/provider_matrix.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/provider_matrix/login_profiles.rs
// ├── tests/provider_matrix/openai_compatible_state_space.rs
// ├── tests/provider_matrix/profile_fixtures.rs
// └── tests/provider_matrix/test_env.rs
// Matches src/lib.rs: the login/bootstrap future's layout exceeds the default query depth.
#![recursion_limit = "256"]
use anyhow::Result;
use jcode::auth::{AuthState, AuthStatus};
use jcode::provider::Provider;
use jcode::provider_catalog::{
    OPENAI_COMPAT_PROFILE, apply_openai_compatible_profile_env, openai_compatible_profiles,
    resolve_openai_compatible_profile,
};
use jcode_provider_openrouter_runtime::OpenRouterProvider;

#[path = "provider_matrix/login_profiles.rs"]
mod login_profiles;
#[path = "provider_matrix/openai_compatible_state_space.rs"]
mod openai_compatible_state_space;
#[path = "provider_matrix/profile_fixtures.rs"]
mod profile_fixtures;
#[path = "provider_matrix/test_env.rs"]
mod test_env;

use test_env::TestEnv;

#[tokio::test]
async fn provider_matrix_account_switch_rebinds_real_runtime_without_changing_model() -> Result<()>
{
    use jcode::auth::codex::{JcodeOpenAiAuthFile, OpenAiAccount};
    use jcode::provider::{RouteSelection, RuntimeKey};
    let env = TestEnv::new()?;
    env.clear_profile_keys();
    let previous_override = jcode::auth::codex::get_active_account_override();
    struct RestoreOverride(Option<String>);
    impl Drop for RestoreOverride {
        fn drop(&mut self) {
            jcode::auth::codex::set_active_account_override(self.0.take());
        }
    }
    let _restore = RestoreOverride(previous_override);
    jcode::auth::codex::set_active_account_override(None);
    jcode::auth::codex::save_auth_file(&JcodeOpenAiAuthFile {
        openai_accounts: ["first", "second", "third"]
            .into_iter()
            .map(|label| OpenAiAccount {
                record_id: None,
                label: label.into(),
                access_token: format!("test-access-{label}"),
                refresh_token: format!("test-refresh-{label}"),
                id_token: None,
                account_id: Some(format!("test-account-{label}")),
                expires_at: Some(4_000_000_000_000),
                email: Some(format!("{label}@example.test")),
            })
            .collect(),
        active_openai_account: Some("first".into()),
    })?;
    AuthStatus::invalidate_cache();
    jcode::cli::startup::register_external_provider_runtimes();
    let runtime: std::sync::Arc<dyn Provider> =
        std::sync::Arc::new(jcode::provider::MultiProvider::with_preference_fast(true));
    let mut agent = jcode::agent::Agent::new(runtime, jcode::tool::Registry::empty());
    agent.persist_session_now()?;
    let model = agent.provider_handle().model();
    for label in ["second", "third", "first"] {
        agent.set_route_selection(&RouteSelection {
            model: model.clone(),
            runtime_key: RuntimeKey::OpenAIOAuth,
            api_method: format!("openai-oauth@{label}"),
            provider_label: "OpenAI".into(),
            detail: String::new(),
        })?;
        let runtime = agent.provider_handle();
        assert_eq!(runtime.model(), model);
        assert_eq!(
            runtime.serving_oauth_account_label().as_deref(),
            Some(label)
        );
        assert_eq!(
            runtime.active_oauth_account_email().as_deref(),
            Some(format!("{label}@example.test").as_str())
        );
        let saved = jcode::session::Session::load(agent.session_id())?;
        assert_eq!(
            saved.route_api_method.as_deref(),
            Some(format!("openai-oauth@{label}").as_str())
        );
        assert_eq!(
            jcode::auth::codex::active_account_label().as_deref(),
            Some("first")
        );
    }
    Ok(())
}

#[test]
fn provider_matrix_env_credentials_activate_openrouter_runtime() -> Result<()> {
    let env = TestEnv::new()?;

    for &profile in openai_compatible_profiles() {
        env.clear_profile_keys();
        apply_openai_compatible_profile_env(Some(profile));
        let resolved = resolve_openai_compatible_profile(profile);
        jcode::env::set_var(&resolved.api_key_env, "matrix-env-secret");
        AuthStatus::invalidate_cache();

        assert_eq!(
            jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
            Some(resolved.api_base.as_str())
        );
        assert_eq!(
            jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
                .ok()
                .as_deref(),
            Some(resolved.api_key_env.as_str())
        );
        assert_eq!(
            jcode_env::var("JCODE_OPENROUTER_ENV_FILE").ok().as_deref(),
            Some(resolved.env_file.as_str())
        );
        assert_eq!(
            jcode_env::var("JCODE_OPENROUTER_CACHE_NAMESPACE")
                .ok()
                .as_deref(),
            Some(resolved.id.as_str())
        );
        assert_eq!(
            jcode_env::var("JCODE_OPENROUTER_PROVIDER_FEATURES")
                .ok()
                .as_deref(),
            Some("0")
        );
        assert!(
            jcode::provider::openrouter::has_credentials(),
            "expected credentials for {}",
            resolved.id
        );
        OpenRouterProvider::new()?;
        assert_eq!(
            AuthStatus::check().openrouter,
            AuthState::NotConfigured,
            "direct compatible runtime must not report native OpenRouter auth"
        );

        jcode::env::remove_var(&resolved.api_key_env);
    }

    Ok(())
}

#[test]
fn provider_matrix_file_credentials_activate_openrouter_runtime() -> Result<()> {
    let env = TestEnv::new()?;

    for &profile in openai_compatible_profiles() {
        env.clear_profile_keys();
        apply_openai_compatible_profile_env(Some(profile));
        let resolved = resolve_openai_compatible_profile(profile);
        let env_file = env.config_dir().join(&resolved.env_file);
        std::fs::write(
            &env_file,
            format!("{}=matrix-file-secret\n", resolved.api_key_env),
        )?;
        AuthStatus::invalidate_cache();

        assert!(
            jcode::provider::openrouter::has_credentials(),
            "expected file credentials for {}",
            resolved.id
        );
        OpenRouterProvider::new()?;
        assert_eq!(
            AuthStatus::check().openrouter,
            AuthState::NotConfigured,
            "direct compatible runtime must not report native OpenRouter auth"
        );

        std::fs::remove_file(env_file)?;
    }

    Ok(())
}

#[test]
fn provider_matrix_custom_compat_overrides_flow_into_runtime() -> Result<()> {
    let env = TestEnv::new()?;
    env.clear_profile_keys();

    jcode::env::set_var(
        "JCODE_OPENAI_COMPAT_API_BASE",
        "https://api.groq.com/openai/v1/",
    );
    jcode::env::set_var("JCODE_OPENAI_COMPAT_API_KEY_NAME", "GROQ_API_KEY");
    jcode::env::set_var("JCODE_OPENAI_COMPAT_ENV_FILE", "groq.env");
    jcode::env::set_var("JCODE_OPENAI_COMPAT_DEFAULT_MODEL", "openai/gpt-oss-120b");

    apply_openai_compatible_profile_env(Some(OPENAI_COMPAT_PROFILE));
    let resolved = resolve_openai_compatible_profile(OPENAI_COMPAT_PROFILE);
    let env_file = env.config_dir().join(&resolved.env_file);
    std::fs::write(
        &env_file,
        format!("{}=matrix-file-secret\n", resolved.api_key_env),
    )?;
    AuthStatus::invalidate_cache();

    assert_eq!(resolved.api_base, "https://api.groq.com/openai/v1");
    assert_eq!(resolved.api_key_env, "GROQ_API_KEY");
    assert_eq!(resolved.env_file, "groq.env");
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
        Some("https://api.groq.com/openai/v1")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some("GROQ_API_KEY")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ENV_FILE").ok().as_deref(),
        Some("groq.env")
    );
    assert!(jcode::provider::openrouter::has_credentials());
    OpenRouterProvider::new()?;
    assert_eq!(
        AuthStatus::check().openrouter,
        AuthState::NotConfigured,
        "direct compatible runtime must not report native OpenRouter auth"
    );

    Ok(())
}

#[test]
fn provider_matrix_custom_local_compat_without_api_key_activates_openrouter_runtime() -> Result<()>
{
    let env = TestEnv::new()?;
    env.clear_profile_keys();

    jcode::env::set_var("JCODE_OPENAI_COMPAT_API_BASE", "http://localhost:11434/v1");

    apply_openai_compatible_profile_env(Some(OPENAI_COMPAT_PROFILE));
    let resolved = resolve_openai_compatible_profile(OPENAI_COMPAT_PROFILE);
    AuthStatus::invalidate_cache();

    assert_eq!(resolved.api_base, "http://localhost:11434/v1");
    assert!(!resolved.requires_api_key);
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ALLOW_NO_AUTH")
            .ok()
            .as_deref(),
        Some("1")
    );
    assert!(jcode::provider::openrouter::has_credentials());
    OpenRouterProvider::new()?;
    assert_eq!(
        AuthStatus::check().openrouter,
        AuthState::NotConfigured,
        "direct compatible runtime must not report native OpenRouter auth"
    );

    Ok(())
}
