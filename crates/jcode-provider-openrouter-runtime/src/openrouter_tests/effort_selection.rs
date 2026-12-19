// Purpose: Check reasoning choices and defaults across profiles, families and model switches.
// Invariants: Respect explicit profile support and discard effort levels invalid for the next model.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn direct_deepseek_profile_exposes_max_reasoning_effort() {
    let provider = OpenRouterProvider {
        profile_id: Some("deepseek".to_string()),
        supports_provider_features: false,
        ..make_custom_compatible_provider()
    };

    assert_eq!(
        provider.available_efforts(),
        vec!["none", "low", "medium", "high", "max", "swarm"]
    );
    provider
        .set_reasoning_effort("max")
        .expect("DeepSeek direct profile should accept max effort");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("max"));
}

#[test]
fn direct_zai_profile_exposes_openai_reasoning_effort_ladder() {
    let provider = OpenRouterProvider {
        profile_id: Some("zai".to_string()),
        supports_provider_features: false,
        ..make_custom_compatible_provider()
    };

    assert_eq!(
        provider.available_efforts(),
        jcode_provider_core::OPENAI_SELECTABLE_EFFORTS
    );
    provider
        .set_reasoning_effort("xhigh")
        .expect("Z.AI Coding Plan should accept xhigh effort");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("xhigh"));
}

#[test]
fn direct_zai_profile_applies_configured_effort_on_construction_and_model_switch() {
    let configured = jcode_base::config::config()
        .provider
        .openai_reasoning_effort
        .as_deref()
        .and_then(OpenRouterProvider::normalize_openai_reasoning_effort);
    assert_eq!(
        OpenRouterProvider::initial_reasoning_effort(None, Some("zai")),
        configured
    );

    let provider = OpenRouterProvider {
        profile_id: Some("zai".to_string()),
        supports_provider_features: false,
        reasoning_effort: Arc::new(RwLock::new(None)),
        ..make_custom_compatible_provider()
    };
    provider.set_model("glm-5.3-flash").unwrap();
    assert_eq!(provider.reasoning_effort(), configured);
}

#[test]
fn named_profile_named_profile_applies_model_specific_efforts_across_model_switches() {
    let profile = jcode_base::config::NamedProviderConfig {
        provider_type: jcode_base::config::NamedProviderType::OpenAiCompatible,
        base_url: "https://example.invalid/v1".into(),
        auth: jcode_base::config::NamedProviderAuth::None,
        default_model: Some("grok-4.7".into()),
        models: vec![
            jcode_base::config::NamedProviderModelConfig {
                id: "grok-4.7".into(),
                reasoning: Some(true),
                reasoning_efforts: vec![
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                    "xhigh".into(),
                ],
                ..Default::default()
            },
            jcode_base::config::NamedProviderModelConfig {
                id: "claude-haiku-4-5".into(),
                reasoning: Some(false),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("acme", &profile)
        .expect("construct named profile");

    assert_eq!(
        provider.available_efforts(),
        vec!["low", "medium", "high", "xhigh", "swarm"]
    );
    provider
        .set_reasoning_effort("xhigh")
        .expect("configured Grok effort should be accepted");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("xhigh"));
    assert!(provider.set_reasoning_effort("max").is_err());

    provider
        .set_model("claude-haiku-4-5")
        .expect("switch to configured no-effort model");
    assert!(provider.available_efforts().is_empty());
    assert!(provider.set_reasoning_effort("high").is_err());

    provider
        .set_model("grok-4.7")
        .expect("switch back to effort-capable model");
    assert_eq!(
        provider.available_efforts(),
        vec!["low", "medium", "high", "xhigh", "swarm"]
    );
    assert_eq!(provider.reasoning_effort(), None);
}

#[test]
fn named_profile_glm_profile_exposes_zai_efforts_and_rejects_openai_only_rungs() {
    let profile = jcode_base::config::NamedProviderConfig {
        provider_type: jcode_base::config::NamedProviderType::OpenAiCompatible,
        base_url: "https://example.invalid/v1".into(),
        auth: jcode_base::config::NamedProviderAuth::None,
        default_model: Some("glm-5.3".into()),
        models: vec![jcode_base::config::NamedProviderModelConfig {
            id: "glm-5.3".into(),
            reasoning: Some(true),
            reasoning_efforts: vec!["low".into(), "high".into(), "max".into()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("acme", &profile)
        .expect("construct named GLM profile");

    assert_eq!(
        provider.available_efforts(),
        vec!["low", "high", "max", "swarm"]
    );
    provider
        .set_reasoning_effort("max")
        .expect("GLM max effort should be accepted");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("max"));
    assert!(provider.set_reasoning_effort("xhigh").is_err());
}

#[test]
fn named_profile_gpt_terra_profile_exposes_openai_efforts() {
    let profile = jcode_base::config::NamedProviderConfig {
        provider_type: jcode_base::config::NamedProviderType::OpenAiCompatible,
        base_url: "https://example.invalid/v1".into(),
        auth: jcode_base::config::NamedProviderAuth::None,
        default_model: Some("gpt-5.6-terra".into()),
        models: vec![jcode_base::config::NamedProviderModelConfig {
            id: "gpt-5.6-terra".into(),
            reasoning: Some(true),
            reasoning_efforts: vec![
                "none".into(),
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("acme", &profile)
        .expect("construct named GPT Terra profile");
    assert_eq!(
        provider.available_efforts(),
        vec!["none", "low", "medium", "high", "xhigh", "max", "swarm",]
    );
    provider
        .set_reasoning_effort("max")
        .expect("GPT Terra max effort should be accepted");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("max"));
}

#[test]
fn openrouter_profile_exposes_unified_reasoning_effort() {
    let provider = make_provider();

    assert_eq!(
        provider.available_efforts(),
        vec!["none", "minimal", "low", "medium", "high", "xhigh", "swarm"]
    );
    provider
        .set_reasoning_effort("minimal")
        .expect("OpenRouter minimal effort should be accepted");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("minimal"));
    provider
        .set_reasoning_effort("max")
        .expect("OpenRouter max alias should be accepted");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("xhigh"));
}

#[test]
fn openrouter_with_openrouter_profile_id_exposes_unified_reasoning_effort() {
    // The default OpenRouter api base matches the "openrouter" OpenAI-compat
    // doctor profile, so `new()` can assign profile_id = Some("openrouter").
    // That runtime is still real OpenRouter and must keep unified reasoning
    // (regression: /effort failed with "Reasoning effort is not supported").
    let provider = OpenRouterProvider {
        profile_id: Some("openrouter".to_string()),
        ..make_provider()
    };

    assert_eq!(
        provider.available_efforts(),
        vec!["none", "minimal", "low", "medium", "high", "xhigh", "swarm"]
    );
    provider
        .set_reasoning_effort("high")
        .expect("OpenRouter with doctor profile id should accept effort");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("high"));
}

#[test]
fn non_deepseek_compatible_profile_does_not_expose_reasoning_effort() {
    let provider = make_custom_compatible_provider();

    assert!(provider.available_efforts().is_empty());
    let error = provider
        .set_reasoning_effort("max")
        .expect_err("generic compatible profile should not expose DeepSeek effort UX");
    assert!(
        error.to_string().contains("not supported"),
        "unexpected error: {error:?}"
    );
}

/// Issue #352: reasoning effort must follow the *model family*, not just the
/// dedicated `deepseek` profile id. A custom compat endpoint (named profile or
/// generic openai-compatible) serving a DeepSeek model supports `/effort`.
#[test]
fn compat_profile_serving_deepseek_model_supports_reasoning_effort() {
    let provider = make_custom_compatible_provider();

    // Non-DeepSeek model on a custom endpoint: no effort support.
    provider.set_model("some-random-model").unwrap();
    assert!(provider.available_efforts().is_empty());
    assert!(provider.set_reasoning_effort("high").is_err());
    assert_eq!(provider.reasoning_effort(), None);

    // DeepSeek-family model: DeepSeek-style efforts become available.
    provider.set_model("deepseek-v4-flash").unwrap();
    assert_eq!(
        provider.available_efforts(),
        vec!["none", "low", "medium", "high", "max", "swarm"]
    );
    provider
        .set_reasoning_effort("high")
        .expect("deepseek model on compat endpoint accepts effort");
    assert_eq!(provider.reasoning_effort(), Some("high".to_string()));
}

/// GPT-family reasoning models served by a direct OpenAI-compatible gateway
/// (e.g. OpenCode Zen's `gpt-5.3-codex-spark`) accept the standard OpenAI
/// `reasoning_effort` field, so the effort command must work for them.
#[test]
fn compat_profile_serving_gpt_family_model_supports_reasoning_effort() {
    let provider = make_custom_compatible_provider();

    for model in [
        "gpt-5.3-codex-spark",
        "gpt-6.1-sol",
        "gpt-5.5",
        "gpt-5.1-codex-mini",
        "o1",
        "o5-mini",
    ] {
        provider.set_model(model).unwrap();
        assert_eq!(
            provider.available_efforts(),
            vec![
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "swarm"
            ],
            "{model} should expose OpenAI effort vocabulary"
        );
        provider
            .set_reasoning_effort("high")
            .unwrap_or_else(|e| panic!("{model} on compat endpoint accepts effort: {e}"));
        assert_eq!(provider.reasoning_effort(), Some("high".to_string()));
        // A direct compatible endpoint receives OpenAI's real max value.
        provider.set_reasoning_effort("max").unwrap();
        assert_eq!(provider.reasoning_effort(), Some("max".to_string()));
    }

    // Explicit config override still wins in the off direction.
    let force_off = OpenRouterProvider {
        reasoning_effort_support: Some(false),
        ..make_custom_compatible_provider()
    };
    force_off.set_model("gpt-5.3-codex-spark").unwrap();
    assert!(force_off.available_efforts().is_empty());
    assert!(force_off.set_reasoning_effort("high").is_err());
}

#[test]
fn compatible_model_switch_clears_an_effort_invalid_for_the_new_vocabulary() {
    let provider = make_custom_compatible_provider();
    provider.set_model("gpt-5.5").unwrap();
    provider.set_reasoning_effort("minimal").unwrap();
    provider.set_model("deepseek-v4").unwrap();
    assert_eq!(provider.reasoning_effort(), None);
    assert!(
        provider.set_reasoning_effort("minimal").is_err(),
        "DeepSeek must reject rather than silently promote minimal to max"
    );
}

/// Issue #352: named-profile config can override effort support explicitly in
/// both directions.
#[test]
fn named_profile_supports_reasoning_effort_config_override() {
    let force_on = OpenRouterProvider {
        reasoning_effort_support: Some(true),
        ..make_custom_compatible_provider()
    };
    force_on.set_model("not-a-deepseek-model").unwrap();
    assert_eq!(
        force_on.available_efforts(),
        vec!["none", "low", "medium", "high", "max", "swarm"]
    );
    force_on
        .set_reasoning_effort("medium")
        .expect("explicit supports_reasoning_effort=true enables effort");
    assert_eq!(force_on.reasoning_effort(), Some("medium".to_string()));

    let force_off = OpenRouterProvider {
        reasoning_effort_support: Some(false),
        ..make_custom_compatible_provider()
    };
    force_off.set_model("deepseek-v4-flash").unwrap();
    assert!(force_off.available_efforts().is_empty());
    assert!(
        force_off.set_reasoning_effort("high").is_err(),
        "explicit supports_reasoning_effort=false suppresses model auto-detection"
    );
}

/// Issue #352: named profiles construct with the user's configured
/// `openai_reasoning_effort` when the profile supports effort, instead of
/// silently ignoring the config.
#[test]
fn named_profile_construction_reads_openai_reasoning_effort_config() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");

    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("deepseek-v4".to_string()),
        supports_reasoning_effort: Some(true),
        ..Default::default()
    };

    let provider =
        OpenRouterProvider::new_named_openai_compatible("custom", &config).expect("provider");
    // The config default is only applied when openai_reasoning_effort is set;
    // with no config value the provider starts with no effort but still
    // supports setting one.
    let initial = provider.reasoning_effort();
    let configured = jcode_base::config::config()
        .provider
        .openai_reasoning_effort
        .clone();
    match configured {
        Some(_) => assert!(initial.is_some(), "configured effort must be honored"),
        None => assert_eq!(initial, None),
    }
    provider
        .set_reasoning_effort("max")
        .expect("explicitly-enabled profile accepts effort");
}

#[test]
fn named_profile_can_disable_reasoning_model_name_heuristics() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("gpt-5.5-enterprise".to_string()),
        disable_reasoning_heuristics: true,
        ..Default::default()
    };

    let provider = OpenRouterProvider::new_named_openai_compatible("enterprise", &config).unwrap();
    assert!(provider.available_efforts().is_empty());
    assert!(provider.set_reasoning_effort("high").is_err());
}
