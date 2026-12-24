// Purpose: Check trust prompts and the sources they allow.
// Invariants: Tests write fake credentials in a temporary home only.
// Outbound module/file tree:
// src/cli/provider_init/tests/external_auth_consent.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/provider_init_tests.rs
use super::*;
use crate::external_auth::pending_external_auth_review_candidates;
use crate::provider_catalog;
use std::collections::HashSet;
use tempfile::TempDir;

#[tokio::test]
#[allow(
    clippy::await_holding_lock,
    reason = "test env locks intentionally stay held across provider init to isolate process-global auth env"
)]
async fn auto_provider_noninteractive_skips_untrusted_external_auth_instead_of_blocking() {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let mut keys: HashSet<String> = [
        "JCODE_HOME",
        "JCODE_NON_INTERACTIVE",
        "JCODE_DEFERRED_AUTH_BOOTSTRAP",
        "JCODE_RELOAD_AUTH_STATUS",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "GITHUB_TOKEN",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
        "JCODE_NAMED_PROVIDER_PROFILE",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    // Auto discovery also accepts direct compatible-provider credentials.
    // For example, an inherited CHUTES_API_KEY legitimately selects OpenRouter
    // even with a fresh JCODE_HOME. This fixture must isolate those keys too,
    // rather than mistaking a configured provider for an external-auth bypass.
    keys.extend(
        provider_catalog::openai_compatible_profiles()
            .iter()
            .map(|profile| profile.api_key_env.to_string()),
    );
    keys.extend(jcode_env::vars_os().filter_map(|(key, _)| {
        let key = key.to_string_lossy().into_owned();
        (key.starts_with("JCODE_OPENROUTER_")
            || key.starts_with("JCODE_OPENAI_COMPAT_")
            || key.starts_with("JCODE_PROVIDER_"))
        .then_some(key)
    }));
    let saved: Vec<(String, Option<String>)> = keys
        .into_iter()
        .map(|key| {
            let value = jcode_env::var(&key).ok();
            (key, value)
        })
        .collect();

    for (key, _) in &saved {
        crate::env::remove_var(key);
    }
    crate::env::set_var("JCODE_HOME", dir.path());
    crate::env::set_var("JCODE_NON_INTERACTIVE", "1");
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();

    let opencode_path = crate::auth::claude::ExternalClaudeAuthSource::OpenCode
        .path()
        .expect("opencode path");
    std::fs::create_dir_all(opencode_path.parent().expect("opencode parent"))
        .expect("create opencode dir");
    std::fs::write(
        &opencode_path,
        serde_json::json!({
            "anthropic": {
                "access": "oc_acc",
                "refresh": "oc_ref",
                "expires": chrono::Utc::now().timestamp_millis() + 60_000
            }
        })
        .to_string(),
    )
    .expect("write opencode auth");

    let result = init_provider_for_validation(&ProviderChoice::Auto, None).await;
    let err = match result {
        Ok(provider) => panic!(
            "auto init should still fail without trusted/direct credentials, got provider {}",
            provider.name()
        ),
        Err(err) => err,
    };
    let message = err.to_string();
    assert!(
        message.contains("No credentials configured") && message.contains("jcode login"),
        "unexpected error: {message}"
    );
    assert!(
        !message.contains("will not read them without confirmation"),
        "auto mode should skip untrusted external auth, not fail with the consent prompt error: {message}"
    );

    // Production `serve` must bind before Desktop can sign in, without a
    // launcher-specific deferred-auth environment variable.
    let daemon_provider = init_provider_for_serve(&ProviderChoice::Auto, None)
        .await
        .expect("credential-free daemon should support onboarding");
    let request_error = match daemon_provider.complete(&[], &[], "test", None).await {
        Ok(_) => panic!("model work must not succeed without credentials"),
        Err(err) => err.to_string(),
    };
    assert!(
        request_error.contains("No model provider configured"),
        "{request_error}"
    );
    assert!(
        request_error.contains("/login") && request_error.contains("/model"),
        "{request_error}"
    );

    // Serve opts in locally, rather than leaking a process-wide exemption.
    assert!(jcode_env::var_os("JCODE_DEFERRED_AUTH_BOOTSTRAP").is_none());
    assert!(init_provider(&ProviderChoice::Auto, None).await.is_err());

    // A serverless `run` worker doesn't open an interactive login prompt.
    // Without the daemon's deferred-auth flag it must still explain how to start.
    crate::env::remove_var("JCODE_NON_INTERACTIVE");
    let Err(error) = init_provider_with_model_policy(
        &ProviderChoice::Auto,
        None,
        false,
        false,
        false,
        true,
        &Default::default(),
    )
    .await
    else {
        panic!("headless worker must not import an untrusted login");
    };
    let message = error.to_string();
    assert!(
        message.contains("jcode login") && message.contains("/login"),
        "{message}"
    );
    assert!(!message.contains("validation"));

    for (key, value) in saved {
        if let Some(value) = value {
            crate::env::set_var(&key, value);
        } else {
            crate::env::remove_var(&key);
        }
    }
    crate::config::invalidate_config_cache();
    crate::auth::AuthStatus::invalidate_cache();
}

#[test]
fn pending_external_auth_review_candidates_include_shared_and_legacy_sources() {
    let _guard = lock_env();
    let dir = TempDir::new().expect("temp dir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", dir.path());

    let opencode_path = crate::auth::external::ExternalAuthSource::OpenCode
        .path()
        .expect("opencode path");
    std::fs::create_dir_all(opencode_path.parent().expect("opencode parent"))
        .expect("create opencode dir");
    std::fs::write(
        &opencode_path,
        serde_json::json!({
            "openai": {
                "type": "oauth",
                "access": "sk-openai",
                "refresh": "refresh",
                "expires": chrono::Utc::now().timestamp_millis() + 60_000
            }
        })
        .to_string(),
    )
    .expect("write opencode auth");

    let codex_path = crate::auth::codex::legacy_auth_file_path().expect("codex path");
    std::fs::create_dir_all(codex_path.parent().expect("codex parent")).expect("create codex dir");
    std::fs::write(
        &codex_path,
        serde_json::json!({
            "tokens": {
                "access_token": "sk-codex",
                "refresh_token": "refresh",
                "expires_at": chrono::Utc::now().timestamp_millis() + 60_000
            }
        })
        .to_string(),
    )
    .expect("write codex auth");

    let candidates = pending_external_auth_review_candidates().expect("candidates");
    assert!(candidates.iter().any(|candidate| {
        candidate.source_name() == "OpenCode auth.json"
            && candidate.provider_summary().contains("OpenAI/Codex")
    }));
    assert!(candidates.iter().any(|candidate| {
        candidate.source_name() == "Codex auth.json"
            && candidate.provider_summary() == "OpenAI/Codex"
    }));

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
