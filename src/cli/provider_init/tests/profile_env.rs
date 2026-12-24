// Purpose: Check the environment that named and compatible profiles set.
// Invariants: An explicitly named profile stays active.
// Outbound module/file tree:
// src/cli/provider_init/tests/profile_env.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// └── src/cli/provider_init_tests.rs
use super::*;
use crate::provider_catalog::{self, resolve_openai_compatible_profile};

#[test]
fn test_openai_compatible_profile_overrides() {
    let _guard = lock_env();
    let keys = [
        "JCODE_OPENAI_COMPAT_API_BASE",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
        "JCODE_OPENAI_COMPAT_DEFAULT_MODEL",
    ];
    let saved: Vec<(String, Option<String>)> = keys
        .iter()
        .map(|k| (k.to_string(), jcode_env::var(k).ok()))
        .collect();

    crate::env::set_var(
        "JCODE_OPENAI_COMPAT_API_BASE",
        "https://api.groq.com/openai/v1/",
    );
    crate::env::set_var("JCODE_OPENAI_COMPAT_API_KEY_NAME", "GROQ_API_KEY");
    crate::env::set_var("JCODE_OPENAI_COMPAT_ENV_FILE", "groq.env");
    crate::env::set_var("JCODE_OPENAI_COMPAT_DEFAULT_MODEL", "openai/gpt-oss-120b");

    let resolved = resolve_openai_compatible_profile(provider_catalog::OPENAI_COMPAT_PROFILE);
    assert_eq!(resolved.api_base, "https://api.groq.com/openai/v1");
    assert_eq!(resolved.api_key_env, "GROQ_API_KEY");
    assert_eq!(resolved.env_file, "groq.env");
    assert_eq!(
        resolved.default_model.as_deref(),
        Some("openai/gpt-oss-120b")
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
}

#[test]
fn test_openai_compatible_profile_rejects_invalid_overrides() {
    let _guard = lock_env();
    let keys = [
        "JCODE_OPENAI_COMPAT_API_BASE",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
    ];
    let saved: Vec<(String, Option<String>)> = keys
        .iter()
        .map(|k| (k.to_string(), jcode_env::var(k).ok()))
        .collect();

    crate::env::set_var("JCODE_OPENAI_COMPAT_API_BASE", "http://example.com/v1");
    crate::env::set_var("JCODE_OPENAI_COMPAT_API_KEY_NAME", "bad-key-name");
    crate::env::set_var("JCODE_OPENAI_COMPAT_ENV_FILE", "../bad.env");

    let resolved = resolve_openai_compatible_profile(provider_catalog::OPENAI_COMPAT_PROFILE);
    assert_eq!(
        resolved.api_base,
        provider_catalog::OPENAI_COMPAT_PROFILE.api_base
    );
    assert_eq!(
        resolved.api_key_env,
        provider_catalog::OPENAI_COMPAT_PROFILE.api_key_env
    );
    assert_eq!(
        resolved.env_file,
        provider_catalog::OPENAI_COMPAT_PROFILE.env_file
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
}

#[test]
fn resolved_profile_default_model_uses_openai_compatible_override() {
    let _guard = lock_env();
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_OPENAI_COMPAT_API_BASE",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
        "JCODE_OPENAI_COMPAT_DEFAULT_MODEL",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();

    crate::env::set_var("JCODE_OPENAI_COMPAT_API_BASE", "http://localhost:11434/v1");
    crate::env::set_var("JCODE_OPENAI_COMPAT_DEFAULT_MODEL", "llama3.2");

    assert_eq!(
        resolved_profile_default_model(provider_catalog::OPENAI_COMPAT_PROFILE).as_deref(),
        Some("llama3.2")
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
}

#[test]
fn apply_login_provider_profile_env_keeps_an_explicit_named_profile() {
    // Regression for #712: `auth-test --provider-profile <name>` cleared
    // JCODE_NAMED_PROVIDER_PROFILE before probing, so the probe evaluated the
    // built-in generic openai-compatible slot and false-negatived every custom
    // named profile.
    let _guard = lock_env();
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();
    for (key, _) in &saved {
        crate::env::remove_var(key);
    }

    crate::env::set_var("JCODE_NAMED_PROVIDER_PROFILE", "company-gateway");
    crate::env::set_var("JCODE_OPENROUTER_API_BASE", "https://gw.example.com/v1");
    crate::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", "COMPANY_GATEWAY_KEY");

    apply_login_provider_profile_env(provider_catalog::OPENCODE_GO_LOGIN_PROVIDER);

    assert_eq!(
        jcode_env::var("JCODE_NAMED_PROVIDER_PROFILE")
            .ok()
            .as_deref(),
        Some("company-gateway"),
        "explicit named profile must survive the auth-test probe setup"
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
        Some("https://gw.example.com/v1"),
        "named profile runtime env must not be replaced by a builtin profile"
    );

    for (key, value) in saved {
        match value {
            Some(value) => crate::env::set_var(&key, value),
            None => crate::env::remove_var(&key),
        }
    }
}

#[test]
fn apply_login_provider_profile_env_preserves_compatible_profile_for_auto_spawn() {
    let _guard = lock_env();
    let saved: Vec<(String, Option<String>)> = [
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_NAMED_PROVIDER_PROFILE",
    ]
    .iter()
    .map(|k| (k.to_string(), jcode_env::var(k).ok()))
    .collect();

    for (key, _) in &saved {
        crate::env::remove_var(key);
    }

    apply_login_provider_profile_env(provider_catalog::OPENCODE_GO_LOGIN_PROVIDER);

    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_BASE").ok().as_deref(),
        Some("https://opencode.ai/zen/go/v1")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some("OPENCODE_GO_API_KEY")
    );
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_ENV_FILE").ok().as_deref(),
        Some("opencode-go.env")
    );
    assert_eq!(
        jcode_env::var("JCODE_PROVIDER_PROFILE_ACTIVE")
            .ok()
            .as_deref(),
        Some("1")
    );

    // Mirrors the daemon child process starting with `--provider auto`: with the
    // active marker present, auto init must not erase the selected profile env.
    provider_catalog::apply_openai_compatible_profile_env(None);
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some("OPENCODE_GO_API_KEY")
    );

    // A later explicit compatible-provider selection in the same process must
    // still replace the active profile instead of being blocked by the marker.
    apply_login_provider_profile_env(provider_catalog::OPENCODE_LOGIN_PROVIDER);
    assert_eq!(
        jcode_env::var("JCODE_OPENROUTER_API_KEY_NAME")
            .ok()
            .as_deref(),
        Some("OPENCODE_API_KEY")
    );
    assert_eq!(
        jcode_env::var("JCODE_PROVIDER_PROFILE_ACTIVE")
            .ok()
            .as_deref(),
        Some("1")
    );

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
}
