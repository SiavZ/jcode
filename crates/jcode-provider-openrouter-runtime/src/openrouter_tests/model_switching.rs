// Purpose: Check routing prefixes, pins, profile identity and named key loading across model switches.
// Invariants: Preserve custom model identifiers and explicit fork pins while removing recognized session prefixes.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_parse_model_spec() {
    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@Fireworks");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Fireworks");
    assert!(!provider.allow_fallbacks);

    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@Fireworks!");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Fireworks");
    assert!(!provider.allow_fallbacks);

    let (model, provider) = parse_model_spec("moonshotai/kimi-k2.5@moonshot");
    assert_eq!(model, "moonshotai/kimi-k2.5");
    let provider = provider.expect("provider");
    assert_eq!(provider.name, "Moonshot AI");

    let (model, provider) = parse_model_spec("anthropic/claude-sonnet-4@auto");
    assert_eq!(model, "anthropic/claude-sonnet-4");
    assert!(provider.is_none());
}

#[test]
fn fork_preserves_explicit_provider_pin() {
    let provider = make_provider();
    provider
        .set_model("z-ai/glm-5.2@Novita")
        .expect("set explicitly pinned model");

    let fork = provider.fork();

    assert_eq!(fork.model(), "z-ai/glm-5.2");
    assert_eq!(
        fork.explicit_provider_pin_for_current_model().as_deref(),
        Some("Novita")
    );
}

#[test]
fn named_openai_compatible_loads_api_key_from_env_file() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp dir");
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path());
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let _api_key = EnvVarGuard::remove("CUSTOM_API_KEY");
    write_test_api_key(&temp, "custom.env", "CUSTOM_API_KEY", "from-env-file");

    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key_env: Some("CUSTOM_API_KEY".to_string()),
        env_file: Some("custom.env".to_string()),
        default_model: Some("custom-model".to_string()),
        ..Default::default()
    };

    OpenRouterProvider::new_named_openai_compatible("custom", &config)
        .expect("provider should load key from env file");
}

#[test]
fn custom_compatible_provider_preserves_claude_like_model_ids() {
    let provider = make_custom_compatible_provider();

    provider.set_model("claude-opus4.6-thinking").unwrap();

    assert_eq!(provider.model(), "claude-opus4.6-thinking");
}

#[test]
fn custom_compatible_provider_preserves_at_sign_model_ids() {
    let provider = make_custom_compatible_provider();

    provider.set_model("gpt-5.4@OpenAI").unwrap();

    assert_eq!(provider.model(), "gpt-5.4@OpenAI");
}

#[test]
fn named_profile_set_model_strips_own_session_routing_prefix() {
    // Session restore persists `<profile>:<model>`; the standalone provider
    // must normalize its own profile prefix back to the bare model id so the
    // upstream API never sees `tokenrouter:MiniMax-M3` (issues #382/#383/#363).
    let provider = OpenRouterProvider {
        profile_id: Some("tokenrouter".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    provider.set_model("tokenrouter:MiniMax-M3").unwrap();
    assert_eq!(provider.model(), "MiniMax-M3");

    // A bound router already consumed its selector. The same bytes here
    // are a literal ID, even when the prefix names another known profile.
    for id in [
        "tokenrouter:MiniMax-M3",
        "kimi:future-777",
        "openai:gpt-5.5",
    ] {
        provider.set_model_id(id).unwrap();
        assert_eq!(provider.model(), id);
    }

    // Bare ids still work unchanged.
    provider.set_model("MiniMax-M3").unwrap();
    assert_eq!(provider.model(), "MiniMax-M3");
}

#[test]
fn named_profile_set_model_strips_other_known_profile_prefix() {
    // A session saved under one built-in OpenAI-compatible profile and
    // reattached under another must still normalize to the bare model id.
    let provider = OpenRouterProvider {
        profile_id: Some("tokenrouter".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    provider.set_model("kimi:kimi-for-coding").unwrap();
    assert_eq!(provider.model(), "kimi-for-coding");
}

#[test]
fn named_profile_set_model_keeps_builtin_routing_prefixes() {
    // Built-in provider routing prefixes must round-trip verbatim so a user can
    // switch the active provider from a saved session.
    let provider = OpenRouterProvider {
        profile_id: Some("tokenrouter".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    for spec in [
        "claude-oauth:claude-opus-4-8",
        "openai-api:gpt-5.4",
        "copilot:gpt-5.4",
    ] {
        provider.set_model(spec).unwrap();
        assert_eq!(provider.model(), spec, "spec {spec} must be preserved");
    }
}

#[test]
fn named_profile_set_model_keeps_unknown_prefix_with_colon() {
    // A `:`-bearing id whose prefix is neither this profile nor a known
    // built-in profile must be preserved verbatim (it may be a real model id).
    let provider = OpenRouterProvider {
        profile_id: Some("tokenrouter".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    provider.set_model("some-vendor:weird-model").unwrap();
    assert_eq!(provider.model(), "some-vendor:weird-model");
}

#[test]
fn openrouter_provider_normalizes_bare_pinned_model_ids() {
    let provider = make_provider();

    provider.set_model("gpt-5.4@OpenAI").unwrap();

    assert_eq!(provider.model(), "openai/gpt-5.4");
}

/// Regression: when the shared interactive server boots an `OpenRouterProvider`
/// without binding `profile_id` (the deferred-auth bootstrap path used by the
/// TUI server), a session-routing `<name>:` prefix for a *user-defined* named
/// provider profile (`[providers.<name>]` in config.toml) must still be
/// stripped before the model id reaches the upstream API. Without this, a
/// resumed/new TUI session sends e.g. `cline:cline-pass/qwen3.7-max` verbatim
/// and the gateway rejects it with 404 model_not_found, even though headless
/// `jcode run` (which binds profile_id in-process) works fine.
#[test]
fn user_named_profile_prefix_is_stripped_even_without_profile_id() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let jcode_home = temp.path().join("jcode-home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", &jcode_home);
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _env = isolate_openrouter_autodetect_env();
    let (api_base, request_rx) = spawn_single_response_chat_server();

    std::fs::create_dir_all(&jcode_home).expect("create test config dir");
    std::fs::write(
        jcode_home.join("config.toml"),
        r#"
[provider]
default_provider = "cline"

[providers.cline]
type = "openai-compatible"
base_url = "https://api.cline.bot/api/v1"
api_key_env = "TEST_CLINE_KEY"
default_model = "cline-pass/qwen3.7-max"
model_catalog = false
"#,
    )
    .expect("write test config");
    jcode_base::config::invalidate_config_cache();

    // Simulate the shared-server provider slot: a generic OpenAI-compatible
    // provider with NO profile_id bound (deferred-auth bootstrap path).
    let provider = OpenRouterProvider {
        api_base,
        profile_id: None,
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    // Session restore / default-model routing hands the provider a
    // `<name>:<model>` spec for the user profile.
    provider
        .set_model("cline:cline-pass/qwen3.7-max")
        .expect("set prefixed model");

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut stream = provider
            .complete(&messages, &[], "", None)
            .await
            .expect("fake chat request should start");
        while let Some(event) = stream.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    let body = parse_captured_request_body(&request);
    assert_eq!(
        body.get("model").and_then(|v| v.as_str()),
        Some("cline-pass/qwen3.7-max"),
        "user-defined named profile prefix must be stripped from the outbound model id; got: {request}"
    );

    jcode_base::config::invalidate_config_cache();
}
/// A named OpenAI-compatible profile keeps the stable machine-facing
/// `Provider::name()` and surfaces its identity through `display_name()`.
///
/// Issue #691 proposed returning `profile_id` from `name()`. That would regress
/// the contract documented on the trait and settled in #329: billing, routing,
/// and provider-class matching key off `name()`, so it must stay constant for a
/// provider class, while user-visible labels come from `display_name()`. This
/// pins both halves so the split cannot be undone by accident.
#[test]
fn named_openai_compatible_provider_keeps_stable_name_and_profile_display_name() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");

    let profile = jcode_base::config::NamedProviderConfig {
        base_url: "https://llm.example.com/v1".to_string(),
        auth: jcode_base::config::NamedProviderAuth::None,
        default_model: Some("example-model".to_string()),
        ..Default::default()
    };

    let provider = OpenRouterProvider::new_named_openai_compatible("example-compat", &profile)
        .expect("named profile should initialize");

    // Machine-facing identity: stable per provider class.
    assert_eq!(
        Provider::name(&provider),
        "openrouter",
        "billing/routing key off name(); it must not become the profile id"
    );
    // User-facing identity: the profile the user configured.
    assert_eq!(provider.runtime_display_name(), "example-compat");
    assert_eq!(Provider::display_name(&provider), "example-compat");
}
