// Purpose: Check what jcode provider add writes and rejects.
// Invariants: Tests use a temporary home and restore the environment.
// Outbound module/file tree:
// src/cli/commands/provider_setup/tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: toml [test]
// └── src/cli/commands/provider_setup.rs
use super::*;
use std::ffi::OsString;

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }

    fn remove(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var(self.key, previous);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

fn base_options() -> ProviderAddOptions {
    ProviderAddOptions {
        name: "my-api".to_string(),
        base_url: "https://llm.example.com/v1".to_string(),
        model: "model-a".to_string(),
        context_window: Some(128_000),
        api_key_env: None,
        api_key: Some("secret-test-key".to_string()),
        api_key_stdin: false,
        no_api_key: false,
        auth: None,
        auth_header: None,
        env_file: None,
        set_default: true,
        overwrite: false,
        provider_routing: false,
        model_catalog: false,
        json: false,
    }
}

#[test]
fn provider_add_writes_named_profile_env_file_and_default() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _key = EnvVarGuard::remove("JCODE_PROVIDER_MY_API_API_KEY");
    let config_path = temp.path().join("config.toml");
    std::fs::write(
        &config_path,
        "# keep this comment\n[provider]\nopenai_reasoning_effort = \"low\"\n",
    )
    .expect("write config");

    let report = configure_provider_profile(base_options()).expect("configure provider");

    assert_eq!(report.profile, "my-api");
    assert_eq!(
        report.auth_test_command,
        "jcode --provider-profile my-api --model model-a auth-test"
    );
    let config = std::fs::read_to_string(&config_path).expect("read config");
    assert!(config.contains("# keep this comment"));
    assert!(config.contains("default_provider = \"my-api\""));
    assert!(config.contains("default_model = \"model-a\""));
    assert!(config.contains("[providers.my-api]"));
    assert!(!config.contains("secret-test-key"));

    let parsed: Config = toml::from_str(&config).expect("valid config");
    assert_eq!(parsed.provider.default_provider.as_deref(), Some("my-api"));
    assert_eq!(parsed.provider.default_model.as_deref(), Some("model-a"));
    let profile = parsed.providers.get("my-api").expect("profile");
    assert_eq!(profile.base_url, "https://llm.example.com/v1");
    assert_eq!(profile.default_model.as_deref(), Some("model-a"));
    assert_eq!(
        profile.api_key_env.as_deref(),
        Some("JCODE_PROVIDER_MY_API_API_KEY")
    );
    assert_eq!(profile.env_file.as_deref(), Some("provider-my-api.env"));
    assert_eq!(profile.models[0].context_window, Some(128_000));

    let env_file = temp
        .path()
        .join("config")
        .join("jcode")
        .join("provider-my-api.env");
    let env_content = std::fs::read_to_string(env_file).expect("env file");
    assert!(env_content.contains("JCODE_PROVIDER_MY_API_API_KEY=secret-test-key"));
}

#[test]
fn refused_provider_add_keeps_the_stored_key() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _key = EnvVarGuard::remove("JCODE_PROVIDER_MY_API_API_KEY");
    configure_provider_profile(base_options()).expect("configure provider");

    let mut again = base_options();
    again.api_key = Some("replacement-key".to_string());
    let error = configure_provider_profile(again).expect_err("duplicate must be refused");
    assert!(error.to_string().contains("already exists"));

    let env_file = temp.path().join("config/jcode/provider-my-api.env");
    let env_content = std::fs::read_to_string(env_file).expect("env file");
    assert!(env_content.contains("JCODE_PROVIDER_MY_API_API_KEY=secret-test-key"));
    assert!(!env_content.contains("replacement-key"));
}

#[test]
fn provider_add_rejects_remote_without_api_key_source() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let mut options = base_options();
    options.api_key = None;
    options.set_default = false;

    let err = configure_provider_profile(options).expect_err("should require key source");
    assert!(err.to_string().contains("needs an API key source"));
}

#[test]
fn provider_add_allows_localhost_without_api_key() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let mut options = base_options();
    options.base_url = "http://localhost:8000/v1".to_string();
    options.model = "local model".to_string();
    options.api_key = None;
    options.set_default = false;

    let report = configure_provider_profile(options).expect("localhost no-auth should work");
    assert_eq!(
        report.auth_test_command,
        "jcode --provider-profile my-api --model 'local model' auth-test"
    );
    let config = std::fs::read_to_string(temp.path().join("config.toml")).expect("config");
    assert!(config.contains("auth = \"none\""));
    assert!(config.contains("requires_api_key = false"));
}

#[test]
fn provider_add_overwrite_handles_commented_headers_and_subtables() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _key = EnvVarGuard::remove("JCODE_PROVIDER_MY_API_API_KEY");
    let config_path = temp.path().join("config.toml");
    std::fs::write(
        &config_path,
        r#"[provider] # main
default_model = "old-model"

[providers.my-api] # old
type = "openai-compatible"
base_url = "https://old.example.com/v1"

[providers.my-api.headers]
X-Old = "1"

[features] # keep
auto_poke = false
"#,
    )
    .expect("write config");

    let mut options = base_options();
    options.overwrite = true;
    configure_provider_profile(options).expect("overwrite provider");

    let config = std::fs::read_to_string(&config_path).expect("read config");
    let parsed: Config = toml::from_str(&config).expect("valid config");
    assert_eq!(parsed.provider.default_provider.as_deref(), Some("my-api"));
    assert_eq!(parsed.provider.default_model.as_deref(), Some("model-a"));
    let profile = parsed.providers.get("my-api").expect("profile");
    assert_eq!(profile.base_url, "https://llm.example.com/v1");
    assert!(profile.headers.is_empty(), "old headers must not survive");
    assert!(!parsed.features.auto_poke, "[features] must survive");
}

#[test]
fn provider_add_keeps_a_config_it_could_not_read() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());
    // Not valid UTF-8, so reading fails although the file exists.
    let unreadable: &[u8] = &[0xff, 0xfe, b'\n'];
    let config_path = temp.path().join("config.toml");
    std::fs::write(&config_path, unreadable).expect("seed");

    let error = configure_provider_profile(base_options())
        .err()
        .map(|error| format!("{error:#}"));
    assert!(
        error
            .as_deref()
            .is_some_and(|text| text.contains("failed to read existing config")),
        "got {error:?}"
    );
    assert_eq!(std::fs::read(&config_path).expect("reread"), unreadable);
}
