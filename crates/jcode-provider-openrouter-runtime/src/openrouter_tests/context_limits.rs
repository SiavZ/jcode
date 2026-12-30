// Purpose: Compare live, persisted, named and family context limits on compatible models.
// Invariants: Route prefixes must not hide a configured window or remap a catalog alias.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn direct_deepseek_profile_uses_static_1m_context_when_catalog_is_absent() {
    let _lock = ENV_LOCK.lock();
    let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", "https://api.deepseek.com");
    let _key_name = EnvVarGuard::set("JCODE_OPENROUTER_API_KEY_NAME", "DEEPSEEK_API_KEY");
    let _api_key = EnvVarGuard::set("DEEPSEEK_API_KEY", "test");
    let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "deepseek");
    let _model = EnvVarGuard::set("JCODE_OPENROUTER_MODEL", "deepseek-v4-flash");
    let _catalog = EnvVarGuard::set("JCODE_OPENROUTER_MODEL_CATALOG", "0");

    let provider = OpenRouterProvider::new().expect("provider");

    assert_eq!(provider.context_window(), 1_000_000);
}

/// #1625: `--provider auto` applies the configured DeepSeek profile through
/// env (API base, key name, cache namespace) without `JCODE_OPENROUTER_MODEL`.
/// The explicit API base disables autodetection, so the model must come from
/// the profile itself, not the OpenRouter `anthropic/claude-sonnet-4` default.
#[test]
fn env_applied_builtin_profile_uses_profile_default_model_not_openrouter_default() {
    let _lock = ENV_LOCK.lock();
    let _clean = isolate_openrouter_autodetect_env();
    let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", "https://api.deepseek.com");
    let _key_name = EnvVarGuard::set("JCODE_OPENROUTER_API_KEY_NAME", "DEEPSEEK_API_KEY");
    let _env_file = EnvVarGuard::set("JCODE_OPENROUTER_ENV_FILE", "deepseek.env");
    let _api_key = EnvVarGuard::set("DEEPSEEK_API_KEY", "test");
    let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "deepseek");
    let _catalog = EnvVarGuard::set("JCODE_OPENROUTER_MODEL_CATALOG", "0");

    let provider = OpenRouterProvider::new().expect("provider");

    assert_eq!(provider.model(), "deepseek-v4-flash");
    assert_eq!(provider.context_window(), 1_000_000);
}

/// DeepSeek renamed `deepseek-v4-flash` to `deepseek-flash`. Its live
/// `/v1/models` now reports `deepseek-flash` and `deepseek-v4-pro`; both are
/// 1M-window models. Without the renamed spelling in the static classifier the
/// Flash id is budgeted at the generic 200K default before the catalog loads.
#[test]
fn direct_deepseek_profile_uses_1m_context_for_listed_models_when_catalog_is_absent() {
    for model in ["deepseek-flash", "deepseek-v4-pro"] {
        let _lock = ENV_LOCK.lock();
        let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", "https://api.deepseek.com");
        let _key_name = EnvVarGuard::set("JCODE_OPENROUTER_API_KEY_NAME", "DEEPSEEK_API_KEY");
        let _api_key = EnvVarGuard::set("DEEPSEEK_API_KEY", "test");
        let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "deepseek");
        let _model = EnvVarGuard::set("JCODE_OPENROUTER_MODEL", model);
        let _catalog = EnvVarGuard::set("JCODE_OPENROUTER_MODEL_CATALOG", "0");

        let provider = OpenRouterProvider::new().expect("provider");

        assert_eq!(provider.context_window(), 1_000_000, "{model}");
    }
}

#[test]
fn conifer_context_fallback_yields_to_live_and_disk_catalog_without_remapping_aliases() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _key = EnvVarGuard::set("CONIFER_API_KEY", "test-conifer-catalog");
    let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "test-conifer-1274");
    // Synthetic future catalog deliberately changes latest aliases in both
    // directions and reintroduces the missing Together route with its own limit.
    let (api_base, request_rx) = spawn_single_response_models_server(
        r#"{"data":[
            {"id":"mistral-large-latest","context_window":128000},
            {"id":"mistral-medium-latest","context_window":512000},
            {"id":"mistral-small-latest","context_window":64000},
            {"id":"nemotron-3-ultra-together","context_window":131072}
        ]}"#,
    );
    let make_provider = || {
        let mut provider = OpenRouterProvider::new_openai_compatible_profile_runtime(
            jcode_base::provider_catalog::CONIFER_PROFILE,
        )
        .expect("Conifer provider");
        // Use the real constructor/metadata without sending any vendor requests.
        provider.api_base = api_base.clone();
        provider
    };
    let provider = make_provider();
    for (model, expected) in [
        ("seed-2.0-pro", 256_000),
        ("gemma-4-31b", 128_000),
        ("llama-4-scout", 327_680),
        ("conifer:grok-4.6", 500_000),
        ("mistral-large-latest", 256_000),
        ("mistral-medium-latest", 256_000),
        ("mistral-small-latest", 256_000),
    ] {
        provider.set_model(model).expect("select fallback model");
        assert_eq!(provider.context_window(), expected, "{model}");
    }
    let alias = "nemotron-3-ultra-together";
    assert!(!provider.static_models.iter().any(|model| model == alias));
    provider
        .set_model(&format!("conifer:{alias}"))
        .expect("explicit legacy selection");
    assert_eq!(
        provider.model(),
        alias,
        "never remap to the DeepInfra route"
    );
    assert_eq!(
        provider.context_window(),
        jcode_provider_core::DEFAULT_CONTEXT_LIMIT
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let fetched = rt
        .block_on(provider.refresh_models())
        .expect("refresh Conifer catalog");
    assert!(fetched.iter().any(|model| model.id == alias));
    provider
        .set_model("mistral-large-latest")
        .expect("select another model before checking discovery");
    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("catalog request");
    assert!(request.starts_with("GET /v1/models "));
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer test-conifer-catalog")
    );
    assert!(
        provider
            .available_models_display()
            .iter()
            .any(|model| model == alias)
    );

    let fresh = make_provider();
    assert!(fresh.models_cache.try_read().unwrap().models.is_empty());
    for (model, expected) in [
        ("mistral-large-latest", 128_000),
        ("mistral-medium-latest", 512_000),
        ("mistral-small-latest", 64_000),
        (alias, 131_072),
    ] {
        provider.set_model(model).expect("select live model");
        fresh
            .set_model(model)
            .expect("restore model before in-memory hydration");
        assert_eq!(provider.model(), model);
        assert_eq!(provider.context_window(), expected, "live: {model}");
        assert_eq!(fresh.context_window(), expected, "disk: {model}");
    }
}

#[test]
fn explicit_cached_context_window_precedes_zai_family_fallback() {
    // GLM-5.1 keeps a 200K static guess (GLM-5.2/5.3 moved to 1M in 083df8805),
    // so the cached 1M window conflicts with it as the regression requires.
    let model = "glm-5.1-issue-1087";
    jcode_base::provider::populate_context_limits(HashMap::from([(model.to_string(), 1_000_000)]));
    let provider = OpenRouterProvider {
        model: Arc::new(RwLock::new(model.to_string())),
        profile_id: Some("zai".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    assert_eq!(
        jcode_base::provider_catalog::openai_compatible_profile_context_limit("zai", model),
        Some(200_000),
        "the regression requires a conflicting static family guess"
    );
    assert_eq!(provider.context_window(), 1_000_000);
}

#[test]
fn named_openai_compatible_model_context_window_overrides_default() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let mut config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("custom-long-context".to_string()),
        models: vec![jcode_base::config::NamedProviderModelConfig {
            id: "custom-long-context".to_string(),
            context_window: Some(512_000),
            reasoning: None,
            reasoning_effort: None,
            input: Vec::new(),
            ..Default::default()
        }],
        ..Default::default()
    };
    config.model_catalog = false;

    let provider =
        OpenRouterProvider::new_named_openai_compatible("custom", &config).expect("provider");

    assert_eq!(provider.context_window(), 512_000);
}

#[test]
fn named_profile_context_window_survives_provider_qualified_model() {
    // Regression for #403: if the runtime model transiently carries the
    // session-routing `<profile>:<model>` prefix, context_window() must still
    // resolve the configured per-model context_window rather than falling
    // through to the (large) provider default and over-budgeting the request.
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let mut config = jcode_base::config::NamedProviderConfig {
        base_url: "http://10.15.15.53:8080/v1".to_string(),
        auth: jcode_base::config::NamedProviderAuth::None,
        default_model: Some("qwen3.6-35b-a2000-128k".to_string()),
        models: vec![jcode_base::config::NamedProviderModelConfig {
            id: "qwen3.6-35b-a2000-128k".to_string(),
            context_window: Some(131_072),
            reasoning: None,
            reasoning_effort: None,
            input: Vec::new(),
            ..Default::default()
        }],
        ..Default::default()
    };
    config.model_catalog = false;
    config.requires_api_key = Some(false);

    let provider = OpenRouterProvider::new_named_openai_compatible("cachyai-a2000", &config)
        .expect("provider");

    // Simulate the poisoned/qualified runtime model that #403 reported.
    {
        let mut model = provider.model.try_write().expect("model lock");
        *model = "cachyai-a2000:qwen3.6-35b-a2000-128k".to_string();
    }

    assert_eq!(provider.context_window(), 131_072);

    // An explicitly configured literal ID takes precedence over that legacy fallback.
    let literal = "cachyai-a2000:qwen3.6-35b-a2000-128k";
    config
        .models
        .push(jcode_base::config::NamedProviderModelConfig {
            id: literal.into(),
            context_window: Some(65_536),
            ..Default::default()
        });
    let provider = OpenRouterProvider::new_named_openai_compatible("cachyai-a2000", &config)
        .expect("provider");
    provider.set_model_id(literal).unwrap();
    assert_eq!(provider.context_window(), 65_536);
}
