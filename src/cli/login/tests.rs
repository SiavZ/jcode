// Purpose: Load the login test modules and check the OpenAI-compatible key login.
// Invariants: Environment changes hold the shared test lock and are restored.
// Outbound module/file tree:
// src/cli/login/tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── src/cli/login.rs
// ├── src/cli/login/reuse_cases_1_tests.rs
// ├── src/cli/login/tests/claude_code_reuse.rs
// ├── src/cli/login/tests/claude_identity.rs
// ├── src/cli/login/tests/muse_login.rs
// └── src/cli/login/tests/pending_login.rs
use super::*;

mod claude_code_reuse;
mod claude_identity;
mod muse_login;
mod pending_login;

#[test]
fn novita_login_saves_private_key_and_rejects_empty_replacement() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_key = jcode_env::var_os("NOVITA_API_KEY");
    crate::env::set_var("JCODE_HOME", temp.path());
    let profile = crate::provider_catalog::NOVITA_PROFILE;
    login_openai_compatible_flow(
        &profile,
        &LoginOptions {
            openai_compatible_api_key: Some(" novita_test_key ".into()),
            ..LoginOptions::default()
        },
    )
    .unwrap();
    let path = crate::storage::app_config_dir()
        .unwrap()
        .join(profile.env_file);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("NOVITA_API_KEY=novita_test_key"));
    // File only (#1386): the key must not be copied into the process env.
    assert_eq!(jcode_env::var_os("NOVITA_API_KEY"), prev_key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let err = login_openai_compatible_flow(
        &profile,
        &LoginOptions {
            openai_compatible_api_key: Some("  ".into()),
            ..LoginOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("No API key provided"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), saved);
    set_or_clear_env("NOVITA_API_KEY", prev_key);
    set_or_clear_env("JCODE_HOME", prev_home);
}

#[test]
fn compatible_logins_read_the_key_from_the_named_env_var() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    std::fs::write(sandbox.root().join("no_telemetry"), "").unwrap();
    let var = "JCODE_TEST_COMPATIBLE_LOGIN_KEY";
    // SAFETY: unique variable name only read by this test.
    jcode_env::set_var(var, " sk-test-secret ");
    let options = LoginOptions {
        openai_compatible_api_key_env: Some(var.into()),
        ..LoginOptions::default()
    };
    for (profile, saved_as) in [
        (crate::provider_catalog::NOVITA_PROFILE, "NOVITA_API_KEY"),
        (
            crate::provider_catalog::OLLAMA_PROFILE,
            crate::provider_catalog::OLLAMA_PROFILE.api_key_env,
        ),
    ] {
        login_openai_compatible_flow(&profile, &options).unwrap();
        let saved = std::fs::read_to_string(sandbox.env_file_path(profile.env_file)).unwrap();
        assert!(saved.contains(&format!("{saved_as}=sk-test-secret\n")));
    }
    jcode_env::remove_var(var);
}

#[test]
fn failed_custom_endpoint_login_saves_nothing() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    std::fs::write(sandbox.root().join("no_telemetry"), "").unwrap();
    let profile = crate::provider_catalog::OPENAI_COMPAT_PROFILE;
    let path = sandbox.env_file_path(profile.env_file);
    let var = "JCODE_TEST_CUSTOM_ENDPOINT_KEY";
    let options = LoginOptions {
        openai_compatible_api_base: Some("https://example.invalid/v1".into()),
        openai_compatible_api_key_env: Some(var.into()),
        openai_compatible_default_model: Some("test-model".into()),
        ..LoginOptions::default()
    };
    let error = login_openai_compatible_flow(&profile, &options).unwrap_err();
    assert!(error.to_string().contains("is not set or empty"));
    assert!(!path.exists());
    assert!(jcode_env::var_os("JCODE_OPENAI_COMPAT_API_BASE").is_none());

    // SAFETY: unique variable name only read by this test.
    jcode_env::set_var(var, "sk-test-secret");
    login_openai_compatible_flow(&profile, &options).unwrap();
    jcode_env::remove_var(var);
    let saved = std::fs::read_to_string(path).unwrap();
    for line in [
        "JCODE_OPENAI_COMPAT_API_BASE=https://example.invalid/v1",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME=JCODE_TEST_CUSTOM_ENDPOINT_KEY",
        "JCODE_OPENAI_COMPAT_DEFAULT_MODEL=test-model",
        "JCODE_TEST_CUSTOM_ENDPOINT_KEY=sk-test-secret",
    ] {
        assert!(saved.lines().any(|saved| saved == line), "missing {line}");
    }
}

#[tokio::test]
async fn failed_gemini_key_login_gives_the_next_step() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    std::fs::write(sandbox.root().join("no_telemetry"), "").unwrap();
    let provider = crate::provider_catalog::resolve_login_provider("gemini").unwrap();
    let options = LoginOptions {
        openai_compatible_api_key: Some("  ".into()),
        ..LoginOptions::default()
    };
    let error = run_login_provider(provider, None, options)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("No API key provided"), "{error}");
    assert!(error.contains("Next step:"), "{error}");
}

fn set_or_clear_env(key: &str, value: Option<std::ffi::OsString>) {
    if let Some(value) = value {
        crate::env::set_var(key, value);
    } else {
        crate::env::remove_var(key);
    }
}

#[path = "reuse_cases_1_tests.rs"]
mod reuse_cases_1;
