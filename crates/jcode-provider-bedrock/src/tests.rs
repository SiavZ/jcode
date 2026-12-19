// Purpose: Isolate AWS credential selection, configuration file lookup and error hints for Bedrock tests.
// Invariants: Serialize environment overrides, restore values before releasing temporary storage and leave live smoke testing opt-in.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-core/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// ├── crates/jcode-provider-bedrock/src/tests/routes.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// └── crates/jcode-provider-bedrock/src/tests/routes.rs
use super::*;
mod inference;
mod routes;

use std::ffi::{OsStr, OsString};
use std::sync::{Mutex, MutexGuard, OnceLock};

// Drop the environment override before the temporary directory, and unlock last.
struct TestEnvGuard {
    _home: EnvVarGuard,
    root: tempfile::TempDir,
    _lock: MutexGuard<'static, ()>,
}

fn lock_test_env() -> TestEnvGuard {
    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let lock = ENV_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = tempfile::tempdir().unwrap();
    let home = EnvVarGuard::set("JCODE_HOME", root.path().as_os_str());
    TestEnvGuard {
        _home: home,
        root,
        _lock: lock,
    }
}

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_core::env::set_var(key, value);
        Self { key, previous }
    }

    fn remove(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_core::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(value) = self.previous.as_ref() {
            jcode_core::env::set_var(self.key, value);
        } else {
            jcode_core::env::remove_var(self.key);
        }
    }
}

#[test]
fn bedrock_env_file_is_isolated_under_jcode_home() {
    let guard = lock_test_env();
    let xdg = tempfile::tempdir().unwrap();
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", xdg.path().as_os_str());
    let _token = EnvVarGuard::remove(API_KEY_ENV);
    let config = guard.root.path().join("config/jcode");
    assert_eq!(jcode_storage::app_config_dir().unwrap(), config);
    assert_eq!(BedrockProvider::configured_bearer_token(), None);

    jcode_provider_env::save_env_value_to_env_file(API_KEY_ENV, ENV_FILE, Some("isolated-token"))
        .unwrap();
    jcode_core::env::remove_var(API_KEY_ENV);
    assert!(
        std::fs::read_to_string(config.join(ENV_FILE))
            .unwrap()
            .contains("isolated-token")
    );
    assert_eq!(
        BedrockProvider::configured_bearer_token().as_deref(),
        Some("isolated-token")
    );
    assert!(std::fs::read_dir(xdg.path()).unwrap().next().is_none());

    // Switching to another sandbox must not read the previous test's fixture.
    let next = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", next.path().as_os_str());
    assert_eq!(BedrockProvider::configured_bearer_token(), None);
}

#[test]
fn detects_env_credentials_requires_region_and_credential_hint() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let _removed = [
        "JCODE_BEDROCK_ENABLE",
        API_KEY_ENV,
        REGION_ENV,
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
        "AWS_PROFILE",
        "JCODE_BEDROCK_PROFILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SHARED_CREDENTIALS_FILE",
        "AWS_CONFIG_FILE",
    ]
    .map(EnvVarGuard::remove);
    jcode_core::env::set_var(REGION_ENV, "us-east-1");
    assert!(!BedrockProvider::has_credentials());
    jcode_core::env::set_var("AWS_PROFILE", "test");
    assert!(BedrockProvider::has_credentials());
}

#[test]
fn explicit_enable_marks_configured_for_instance_metadata_credentials() {
    let _guard = lock_test_env();
    let _enabled = EnvVarGuard::set("JCODE_BEDROCK_ENABLE", "1");
    assert!(BedrockProvider::has_credentials());
}

#[test]
fn detects_bedrock_login_env_file_credentials() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let _removed = [
        "JCODE_BEDROCK_ENABLE",
        API_KEY_ENV,
        REGION_ENV,
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
        "AWS_PROFILE",
        "JCODE_BEDROCK_PROFILE",
        "AWS_ACCESS_KEY_ID",
    ]
    .map(EnvVarGuard::remove);

    assert!(!BedrockProvider::has_credentials());
    jcode_provider_env::save_env_value_to_env_file(API_KEY_ENV, ENV_FILE, Some("test-key"))
        .unwrap();
    jcode_core::env::remove_var(API_KEY_ENV);
    assert!(!BedrockProvider::has_credentials());

    jcode_provider_env::save_env_value_to_env_file(REGION_ENV, ENV_FILE, Some("us-east-2"))
        .unwrap();
    jcode_core::env::remove_var(REGION_ENV);

    assert_eq!(
        BedrockProvider::configured_bearer_token().as_deref(),
        Some("test-key")
    );
    assert_eq!(
        BedrockProvider::configured_region().as_deref(),
        Some("us-east-2")
    );
    assert!(BedrockProvider::has_credentials());
}

#[test]
fn configured_profile_from_bedrock_env_overrides_stale_bearer_token() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let _removed = [
        "JCODE_BEDROCK_ENABLE",
        API_KEY_ENV,
        REGION_ENV,
        "AWS_REGION",
        "AWS_DEFAULT_REGION",
        "AWS_PROFILE",
        "JCODE_BEDROCK_PROFILE",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SHARED_CREDENTIALS_FILE",
        "AWS_CONFIG_FILE",
    ]
    .map(EnvVarGuard::remove);

    jcode_provider_env::save_env_value_to_env_file(
        API_KEY_ENV,
        ENV_FILE,
        Some("expired-bearer-token"),
    )
    .unwrap();
    jcode_provider_env::save_env_value_to_env_file(REGION_ENV, ENV_FILE, Some("us-east-2"))
        .unwrap();
    jcode_provider_env::save_env_value_to_env_file(
        "JCODE_BEDROCK_PROFILE",
        ENV_FILE,
        Some("jcode-operator"),
    )
    .unwrap();

    assert_eq!(
        BedrockProvider::configured_profile().as_deref(),
        Some("jcode-operator")
    );
    assert_eq!(
        BedrockProvider::configured_bearer_token().as_deref(),
        Some("expired-bearer-token")
    );
    assert_eq!(BedrockProvider::configured_bearer_token_for_runtime(), None);
    assert!(BedrockProvider::has_credentials());
}

#[test]
fn error_classification_mentions_model_access() {
    let message = BedrockProvider::classify_error_message(
        "ValidationException: The provided model identifier is invalid",
    );
    assert!(message.contains("model"));
    assert!(message.contains("region"));
}

#[test]
fn error_classification_mentions_legacy_models() {
    let message = BedrockProvider::classify_error_message(
        "Access denied. This Model is marked by provider as Legacy and you have not been actively using the model in the last 30 days",
    );
    assert!(message.contains("legacy"));
    assert!(message.contains("active"));
    assert!(!message.starts_with("AWS IAM denied"));
}

#[test]
fn tool_use_streaming_error_is_not_classified_as_legacy_sdk_type_name() {
    let message = BedrockProvider::classify_error_message(
        "ValidationException: This model doesn't support tool use in streaming mode. extensions_1x: {hyper_util::client::legacy::connect::http::HttpInfo}",
    );
    assert!(message.contains("does not support tool use"));
    assert!(!message.starts_with("This Bedrock model is marked as legacy"));
}

#[test]
fn expired_sso_error_is_concise_and_actionable() {
    let message = BedrockProvider::classify_error_message(
        "ServiceError(ServiceError { source: AccessDeniedException(AccessDeniedException { message: Some(\"Bearer Token has expired\") }) })",
    );
    assert_eq!(
        message,
        "AWS SSO/session credentials look expired. Run `aws sso login --profile <profile>` and retry."
    );
}

#[test]
fn missing_credentials_error_omits_sdk_blob() {
    let message = BedrockProvider::classify_error_message(
        "CredentialsNotLoaded: could not load credentials from any provider; extensions_1x: noisy sdk internals",
    );
    assert!(message.contains("AWS credentials were not found"));
    assert!(!message.contains("extensions_1x"));
}

#[tokio::test]
#[ignore = "requires AWS credentials and enabled Bedrock model access"]
async fn bedrock_live_smoke_test() {
    if jcode_env::var("JCODE_BEDROCK_LIVE_TEST").ok().as_deref() != Some("1") {
        return;
    }
    let provider = BedrockProvider::new();
    let output = provider
        .complete_simple("say bedrock ok and nothing else", "")
        .await
        .expect("live Bedrock completion");
    assert!(output.to_ascii_lowercase().contains("bedrock ok"));
}
