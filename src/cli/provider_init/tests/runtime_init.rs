// Purpose: Check which provider and model a startup selects.
// Invariants: No test contacts a provider.
// Outbound module/file tree:
// src/cli/provider_init/tests/runtime_init.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/provider_init_tests.rs
use super::*;
use tempfile::TempDir;

#[test]
fn test_init_provider_jcode_delegates_runtime_profile_to_wrapper() {
    let _guard = lock_env();
    // Sandbox JCODE_HOME: with the real home, persisted auth/credential state
    // (e.g. a pinned anthropic api-key route) re-pins JCODE_RUNTIME_PROVIDER
    // during MultiProvider construction and breaks the assertions below.
    let dir = TempDir::new().expect("temp dir");
    let saved_home = jcode_env::var("JCODE_HOME").ok();
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::subscription_catalog::clear_runtime_env();
    crate::env::remove_var("JCODE_OPENROUTER_MODEL");
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    crate::env::remove_var("JCODE_ACTIVE_PROVIDER");
    crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");

    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let provider = runtime
        .block_on(init_provider(&ProviderChoice::Jcode, None))
        .expect("init jcode provider");

    // Display name is Jcode Subscription since b7b5977f8 (subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME).
    assert_eq!(
        provider.name(),
        crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
    );
    assert!(crate::subscription_catalog::is_runtime_mode_enabled());
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_MODEL").ok().as_deref(),
        Some(crate::subscription_catalog::default_model().id)
    );
    assert_eq!(
        jcode_env::var("JCODE_ACTIVE_PROVIDER").ok().as_deref(),
        Some("openrouter")
    );
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").ok().as_deref(),
        Some("jcode")
    );
    assert_eq!(
        jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT")
            .ok()
            .as_deref(),
        Some("1")
    );

    crate::subscription_catalog::clear_runtime_env();
    crate::env::remove_var("JCODE_OPENROUTER_MODEL");
    crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
    crate::env::remove_var("JCODE_ACTIVE_PROVIDER");
    crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");
    match saved_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[tokio::test]
#[allow(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global runtime env"
)]
async fn init_provider_for_ollama_reapplies_local_compat_runtime_env_after_disabling_subscription_mode()
 {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_HOME",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();

    crate::env::set_var("JCODE_HOME", dir.path());
    // A jcode session exports its named profile; it must not leak into Ollama init.
    crate::env::remove_var("JCODE_NAMED_PROVIDER_PROFILE");
    crate::env::remove_var("JCODE_PROVIDER_PROFILE_ACTIVE");
    crate::subscription_catalog::apply_runtime_env();

    let provider = init_provider_for_validation(&ProviderChoice::Ollama, Some("llama3.2"))
        .await
        .expect("init ollama provider");

    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
        Some("http://localhost:11434/v1")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some("OLLAMA_API_KEY")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ENV_FILE").ok().as_deref(),
        Some("ollama.env")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ALLOW_NO_AUTH")
            .ok()
            .as_deref(),
        Some("1")
    );
    assert_eq!(
        jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT")
            .ok()
            .as_deref(),
        Some("1")
    );
    assert_eq!(
        jcode_env::var("JCODE_ACTIVE_PROVIDER").ok().as_deref(),
        Some("openrouter")
    );
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").ok().as_deref(),
        Some("openai-compatible")
    );
    assert_eq!(provider.name(), "openrouter");
    assert_eq!(provider.model(), "llama3.2");

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
}

#[tokio::test]
#[allow(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global runtime env"
)]
async fn auto_provider_uses_config_default_named_no_auth_provider() {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_HOME",
        "JCODE_NON_INTERACTIVE",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "GITHUB_TOKEN",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_DEFAULT_MODEL",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();

    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
    for key in [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "GITHUB_TOKEN",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_DEFAULT_MODEL",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ] {
        crate::env::remove_var(key);
    }
    std::fs::write(
        dir.path().join("config.toml"),
        r#"
[provider]
default_provider = "ollama-local"
default_model = "llama3.1:8b"

[providers.ollama-local]
type = "openai-compatible"
base_url = "http://localhost:11434/v1"
auth = "none"
default_model = "llama3.1:8b"
requires_api_key = false

[[providers.ollama-local.models]]
id = "llama3.1:8b"
"#,
    )
    .expect("write config");
    crate::config::invalidate_config_cache();

    let provider = init_provider_for_validation(&ProviderChoice::Auto, None)
        .await
        .expect("auto provider should honor config default_provider named profile");

    assert_eq!(provider.model(), "llama3.1:8b");
    assert!(provider.model_routes().iter().any(|route| {
        route.provider == "ollama-local" && route.model == "llama3.1:8b" && route.available
    }));

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
    crate::config::invalidate_config_cache();
}
