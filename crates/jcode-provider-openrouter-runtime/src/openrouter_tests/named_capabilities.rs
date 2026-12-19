// Purpose: Exercise named model effort ladders and chat restrictions.
// Invariants: Model-specific settings override defaults and generation-only entries cannot become the chat model.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
use super::*;

#[test]
fn named_profile_model_reasoning_overrides_capability_and_default_effort() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("reasoning-custom".to_string()),
        disable_reasoning_heuristics: true,
        models: vec![
            jcode_base::config::NamedProviderModelConfig {
                id: "reasoning-custom".to_string(),
                reasoning: Some(true),
                reasoning_effort: Some("high".to_string()),
                ..Default::default()
            },
            jcode_base::config::NamedProviderModelConfig {
                id: "gpt-5-disabled".to_string(),
                reasoning: Some(false),
                ..Default::default()
            },
            jcode_base::config::NamedProviderModelConfig {
                id: "reasoning-mini".to_string(),
                reasoning: Some(true),
                reasoning_effort: Some("low".to_string()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let provider = OpenRouterProvider::new_named_openai_compatible("custom", &config).unwrap();
    assert_eq!(provider.reasoning_effort(), Some("high".to_string()));
    assert!(provider.available_efforts().contains(&"xhigh"));

    provider.set_model("gpt-5-disabled").unwrap();
    assert!(provider.available_efforts().is_empty());
    assert_eq!(provider.reasoning_effort(), None);

    provider.set_model("reasoning-mini").unwrap();
    assert_eq!(provider.reasoning_effort(), Some("low".to_string()));
}

#[test]
fn named_profile_model_uses_explicit_reasoning_effort_ladder() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("kimi-k3".to_string()),
        disable_reasoning_heuristics: true,
        models: vec![jcode_base::config::NamedProviderModelConfig {
            id: "kimi-k3".to_string(),
            reasoning_efforts: vec!["low".to_string(), "high".to_string(), "max".to_string()],
            reasoning_effort: Some("max".to_string()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("custom", &config).unwrap();
    assert_eq!(
        provider.available_efforts(),
        vec!["low", "high", "max", "swarm"]
    );
    assert_eq!(provider.reasoning_effort(), Some("max".to_string()));
}

#[test]
fn named_profile_excludes_generation_only_from_chat_and_rejects_switch() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let config = jcode_base::config::NamedProviderConfig {
        base_url: "https://compat.example.test/v1".to_string(),
        api_key: Some("test".to_string()),
        default_model: Some("chat-model".to_string()),
        models: vec![
            jcode_base::config::NamedProviderModelConfig {
                id: "chat-model".to_string(),
                input: vec!["text".to_string()],
                supports_chat: Some(true),
                output: vec!["text".to_string()],
                ..Default::default()
            },
            jcode_base::config::NamedProviderModelConfig {
                id: "video-model".to_string(),
                input: vec!["text".to_string()],
                output: vec!["video".to_string()],
                supports_chat: Some(false),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("custom", &config).unwrap();
    let models = provider.available_models_display();
    assert!(models.contains(&"chat-model".to_string()));
    assert!(!models.contains(&"video-model".to_string()));
    assert!(provider.set_model("video-model").is_err());
}
