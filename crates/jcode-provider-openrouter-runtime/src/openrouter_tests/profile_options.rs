// Purpose: Verify strict schemas, subscription route identity and configured extra request fields.
// Invariants: Require the subscription endpoint and matching credentials and preserve explicit body overrides.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: toml [test]
use super::*;

#[test]
fn strict_openai_schema_endpoint_detects_mistral_profile() {
    // Mistral direct profile rejects non-standard reasoning_content/thinking
    // fields with a 422 (issue #261), so it must be flagged strict.
    assert!(OpenRouterProvider::strict_openai_schema_endpoint(
        Some("mistral"),
        "https://api.mistral.ai/v1"
    ));
    assert!(OpenRouterProvider::strict_openai_schema_endpoint(
        Some("MISTRAL"),
        "https://example.com/v1"
    ));
}

#[test]
fn strict_openai_schema_endpoint_detects_mistral_api_base() {
    assert!(OpenRouterProvider::strict_openai_schema_endpoint(
        None,
        "https://api.mistral.ai/v1"
    ));
    assert!(OpenRouterProvider::strict_openai_schema_endpoint(
        Some("custom"),
        "https://API.MISTRAL.AI/v1"
    ));
}

#[test]
fn strict_openai_schema_endpoint_allows_other_providers() {
    assert!(!OpenRouterProvider::strict_openai_schema_endpoint(
        Some("deepseek"),
        "https://api.deepseek.com"
    ));
    assert!(!OpenRouterProvider::strict_openai_schema_endpoint(
        None,
        "https://openrouter.ai/api/v1"
    ));
    assert!(!OpenRouterProvider::strict_openai_schema_endpoint(
        Some("openai"),
        "https://api.openai.com/v1"
    ));
}

#[test]
fn runtime_display_name_for_profile_runtime_instance() {
    // Direct unit coverage of the per-instance resolver used by
    // `Provider::display_name`.
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let _key = EnvVarGuard::set("NVIDIA_API_KEY", "nim-test-key");

    let nim = OpenRouterProvider::new_openai_compatible_profile_runtime(
        jcode_base::provider_catalog::NVIDIA_NIM_PROFILE,
    )
    .expect("build nvidia-nim runtime");
    assert_eq!(nim.runtime_display_name(), "NVIDIA NIM");
    assert_eq!(Provider::name(&nim), "openrouter");
}

#[test]
fn jcode_subscription_runtime_has_explicit_display_and_route_identity() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let _base = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_BASE",
        jcode_base::subscription_catalog::DEFAULT_JCODE_API_BASE,
    );
    let _key_name = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_KEY_NAME",
        jcode_base::subscription_catalog::JCODE_API_KEY_ENV,
    );
    let _env_file = EnvVarGuard::set(
        "JCODE_OPENROUTER_ENV_FILE",
        jcode_base::subscription_catalog::JCODE_ENV_FILE,
    );
    let _provider_features = EnvVarGuard::set("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    let _transport = EnvVarGuard::set("JCODE_OPENROUTER_TRANSPORT_STATE", "jcode-subscription");
    let _key = EnvVarGuard::set(
        jcode_base::subscription_catalog::JCODE_API_KEY_ENV,
        "jcode_test_subscription_key",
    );

    let provider = OpenRouterProvider::new().expect("build jcode subscription runtime");
    assert_eq!(provider.runtime_display_name(), "Jcode Subscription");
    assert_eq!(Provider::display_name(&provider), "Jcode Subscription");
    assert_eq!(Provider::name(&provider), "openrouter");
    assert_eq!(
        provider.direct_openai_compatible_route_parts(),
        Some((
            "Jcode Subscription".to_string(),
            "jcode-subscription".to_string(),
            jcode_base::subscription_catalog::DEFAULT_JCODE_API_BASE.to_string(),
        ))
    );
}

#[test]
fn non_subscription_runtimes_keep_existing_display_and_route_identity() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let _openrouter_key = EnvVarGuard::set("OPENROUTER_API_KEY", "openrouter-test-key");

    let openrouter =
        OpenRouterProvider::new_openrouter_api_key_runtime().expect("build OpenRouter runtime");
    assert_eq!(openrouter.runtime_display_name(), "OpenRouter");
    assert_eq!(Provider::display_name(&openrouter), "OpenRouter");
    assert_eq!(openrouter.direct_openai_compatible_route_parts(), None);

    let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", "https://example.com/v1");
    let _key_name = EnvVarGuard::set("JCODE_OPENROUTER_API_KEY_NAME", "GENERIC_API_KEY");
    let _provider_features = EnvVarGuard::set("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    let _transport = EnvVarGuard::set("JCODE_OPENROUTER_TRANSPORT_STATE", "direct-compatible");
    let _generic_key = EnvVarGuard::set("GENERIC_API_KEY", "generic-test-key");

    let compatible = OpenRouterProvider::new().expect("build generic compatible runtime");
    assert_eq!(compatible.runtime_display_name(), "OpenAI-compatible");
    assert_eq!(Provider::display_name(&compatible), "OpenAI-compatible");
    assert_eq!(
        compatible.direct_openai_compatible_route_parts(),
        Some((
            "OpenAI-compatible".to_string(),
            "openai-compatible".to_string(),
            "https://example.com/v1".to_string(),
        ))
    );
}

#[test]
fn custom_endpoint_using_jcode_key_name_is_not_a_subscription_runtime() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", "https://example.com/v1");
    let _key_name = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_KEY_NAME",
        jcode_base::subscription_catalog::JCODE_API_KEY_ENV,
    );
    let _provider_features = EnvVarGuard::set("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    let _key = EnvVarGuard::set(
        jcode_base::subscription_catalog::JCODE_API_KEY_ENV,
        "custom-endpoint-test-key",
    );

    let provider = OpenRouterProvider::new().expect("build custom endpoint runtime");
    assert_eq!(provider.runtime_display_name(), "OpenAI-compatible");
    assert_eq!(
        provider.direct_openai_compatible_route_parts(),
        Some((
            "OpenAI-compatible".to_string(),
            "openai-compatible".to_string(),
            "https://example.com/v1".to_string(),
        ))
    );
}

#[test]
fn resolve_extra_body_returns_none_when_unset() {
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::remove("JCODE_OPENAI_EXTRA_BODY");
    assert!(OpenRouterProvider::resolve_extra_body(None, "nonexistent.env").is_none());
}

#[test]
fn resolve_extra_body_parses_env_json_object() {
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::set(
        "JCODE_OPENAI_EXTRA_BODY",
        r#"{"chat_template_kwargs":{"thinking":true,"reasoning_effort":"high"}}"#,
    );
    let extra =
        OpenRouterProvider::resolve_extra_body(None, "nonexistent.env").expect("extra body");
    let kwargs = extra
        .get("chat_template_kwargs")
        .and_then(|v| v.as_object())
        .expect("chat_template_kwargs object");
    assert_eq!(kwargs.get("thinking"), Some(&serde_json::json!(true)));
    assert_eq!(
        kwargs.get("reasoning_effort"),
        Some(&serde_json::json!("high"))
    );
}

#[test]
fn resolve_extra_body_ignores_invalid_env_json() {
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::set("JCODE_OPENAI_EXTRA_BODY", "not-json");
    assert!(OpenRouterProvider::resolve_extra_body(None, "nonexistent.env").is_none());
}

#[test]
fn resolve_extra_body_ignores_non_object_env_json() {
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::set("JCODE_OPENAI_EXTRA_BODY", "[1,2,3]");
    assert!(OpenRouterProvider::resolve_extra_body(None, "nonexistent.env").is_none());
}

#[test]
fn resolve_extra_body_merges_config_and_env_with_env_override() {
    let _lock = ENV_LOCK.lock();
    let config = serde_json::json!({
        "chat_template_kwargs": {"thinking": false},
        "config_only": 1,
    });
    let _guard = EnvVarGuard::set(
        "JCODE_OPENAI_EXTRA_BODY",
        r#"{"chat_template_kwargs":{"thinking":true},"env_only":2}"#,
    );
    let extra = OpenRouterProvider::resolve_extra_body(Some(&config), "nonexistent.env")
        .expect("merged extra body");
    // Env overrides the colliding key.
    assert_eq!(
        extra
            .get("chat_template_kwargs")
            .and_then(|v| v.get("thinking")),
        Some(&serde_json::json!(true))
    );
    // Non-colliding keys from both sources survive.
    assert_eq!(extra.get("config_only"), Some(&serde_json::json!(1)));
    assert_eq!(extra.get("env_only"), Some(&serde_json::json!(2)));
}

#[test]
fn resolve_extra_body_ignores_non_object_config() {
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::remove("JCODE_OPENAI_EXTRA_BODY");
    let config = serde_json::json!("not an object");
    assert!(OpenRouterProvider::resolve_extra_body(Some(&config), "nonexistent.env").is_none());
}

#[test]
fn named_profile_extra_body_threads_into_provider() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let _extra_guard = EnvVarGuard::remove("JCODE_OPENAI_EXTRA_BODY");

    let mut profile = jcode_base::config::NamedProviderConfig {
        base_url: "https://integrate.api.nvidia.com/v1".to_string(),
        auth: jcode_base::config::NamedProviderAuth::None,
        requires_api_key: Some(false),
        ..Default::default()
    };
    profile.extra_body = Some(serde_json::json!({
        "chat_template_kwargs": {"thinking": true, "reasoning_effort": "high"}
    }));

    let provider = OpenRouterProvider::new_named_openai_compatible("my-nim", &profile)
        .expect("build named provider");
    let extra = provider.extra_body.as_ref().expect("extra body present");
    assert_eq!(
        extra
            .get("chat_template_kwargs")
            .and_then(|v| v.get("reasoning_effort")),
        Some(&serde_json::json!("high"))
    );
}

#[test]
fn named_provider_config_deserializes_nested_extra_body_toml() {
    // Verifies the exact `config.toml` shape documented in the README:
    // a nested `[providers.<name>.extra_body.chat_template_kwargs]` table
    // round-trips into the `serde_json::Value` field correctly.
    let toml_str = r#"
type = "openai-compatible"
base_url = "https://integrate.api.nvidia.com/v1"
api_key_env = "NVIDIA_API_KEY"
default_model = "deepseek-ai/deepseek-v4-flash"

[extra_body.chat_template_kwargs]
thinking = true
reasoning_effort = "high"
"#;
    let profile: jcode_base::config::NamedProviderConfig =
        toml::from_str(toml_str).expect("parse named provider toml");
    let extra = profile.extra_body.as_ref().expect("extra_body present");
    let kwargs = extra
        .get("chat_template_kwargs")
        .and_then(|v| v.as_object())
        .expect("chat_template_kwargs object");
    assert_eq!(kwargs.get("thinking"), Some(&serde_json::json!(true)));
    assert_eq!(
        kwargs.get("reasoning_effort"),
        Some(&serde_json::json!("high"))
    );

    // And the resolver hands it back unchanged when no env override is set.
    let _lock = ENV_LOCK.lock();
    let _guard = EnvVarGuard::remove("JCODE_OPENAI_EXTRA_BODY");
    let resolved =
        OpenRouterProvider::resolve_extra_body(profile.extra_body.as_ref(), "nonexistent.env")
            .expect("resolved extra body");
    assert_eq!(
        resolved
            .get("chat_template_kwargs")
            .and_then(|v| v.get("reasoning_effort")),
        Some(&serde_json::json!("high"))
    );
}
