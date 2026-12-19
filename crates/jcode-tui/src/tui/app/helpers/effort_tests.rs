// Purpose: Check inferred and configured effort ladders and the root level shown for swarm modes.
// Invariants: Honor explicit disablement and model-specific vocabularies before provider defaults.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/effort_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/model_reasoning.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// └── crates/jcode-tui/src/tui/app/helpers.rs
use super::{
    effort_display_label, effort_display_label_with_root, inferred_reasoning_efforts,
    named_profile_reasoning_efforts,
};
#[test]
fn inferred_reasoning_efforts_use_provider_specific_order_and_max_semantics() {
    assert_eq!(
        inferred_reasoning_efforts(Some("openai"), Some("gpt-5.4")),
        vec![
            "none", "minimal", "low", "medium", "high", "xhigh", "max", "swarm"
        ],
        "OpenAI exposes max as a real Responses API effort level"
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("openai-compatible:custom"), Some("o5-mini")),
        jcode_provider_core::OPENAI_SELECTABLE_EFFORTS,
        "direct compatible routes must preserve OpenAI max instead of aliasing it to xhigh"
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("anthropic"), Some("claude-sonnet-4-6")),
        vec!["none", "low", "medium", "high", "max", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("anthropic"), Some("claude-opus-4-7")),
        vec!["none", "low", "medium", "high", "xhigh", "max", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("openrouter"), Some("anthropic/claude-sonnet-4.6")),
        vec!["none", "minimal", "low", "medium", "high", "xhigh", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("openrouter"), Some("deepseek/deepseek-r1")),
        vec!["none", "minimal", "low", "medium", "high", "xhigh", "swarm"],
        "OpenRouter uses unified reasoning where max is only an alias, not a cycle level"
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("deepseek"), Some("deepseek-v4-pro")),
        vec!["none", "low", "medium", "high", "max", "swarm"],
        "DeepSeek direct keeps max as a real provider level"
    );
    assert!(inferred_reasoning_efforts(Some("ollama"), Some("llama3")).is_empty());
}

#[test]
fn named_compatible_profile_exposes_explicit_effort_levels_to_remote_client() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(true),
            ..Default::default()
        },
    );

    assert_eq!(
        named_profile_reasoning_efforts(&config, Some("custom"), Some("kimi-k3")),
        Some(jcode_provider_core::DEEPSEEK_SELECTABLE_EFFORTS.to_vec()),
    );
}

#[test]
fn named_compatible_profile_uses_per_model_effort_vocabulary() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "acme".into(),
        crate::config::NamedProviderConfig {
            models: vec![crate::config::NamedProviderModelConfig {
                id: "kimi-k3".into(),
                reasoning: Some(true),
                reasoning_efforts: vec!["low".into(), "high".into(), "max".into()],
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    assert_eq!(
        named_profile_reasoning_efforts(&config, Some("openai-compatible:acme"), Some("kimi-k3")),
        Some(vec!["low", "high", "max", "swarm"]),
    );
}

#[test]
fn named_profile_model_catalog_exposes_model_specific_effort_ladders() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "acme".into(),
        crate::config::NamedProviderConfig {
            models: [
                ("grok-4.7", &["low", "medium", "high", "xhigh"][..]),
                ("grok-4.5", &["low", "medium", "high"][..]),
                (
                    "claude-fable-5.1",
                    &["low", "medium", "high", "xhigh", "max"][..],
                ),
                (
                    "claude-haiku-5-5",
                    &["low", "medium", "high", "xhigh", "max"][..],
                ),
                ("gemini-3.5-flash", &["low", "medium", "high"][..]),
            ]
            .into_iter()
            .map(|(id, efforts)| crate::config::NamedProviderModelConfig {
                id: id.into(),
                reasoning_efforts: efforts.iter().map(|effort| (*effort).into()).collect(),
                ..Default::default()
            })
            .collect(),
            ..Default::default()
        },
    );
    for (model, mut expected) in [
        ("grok-4.7", vec!["low", "medium", "high", "xhigh"]),
        ("grok-4.5", vec!["low", "medium", "high"]),
        (
            "claude-fable-5.1",
            vec!["low", "medium", "high", "xhigh", "max"],
        ),
        (
            "claude-haiku-5-5",
            vec!["low", "medium", "high", "xhigh", "max"],
        ),
        ("gemini-3.5-flash", vec!["low", "medium", "high"]),
    ] {
        expected.extend(["swarm"]);
        assert_eq!(
            named_profile_reasoning_efforts(&config, Some("openai-compatible:acme"), Some(model)),
            Some(expected),
            "unexpected effort ladder for {model}",
        );
    }
}

#[test]
fn named_profile_glm_models_use_zai_effort_vocabulary() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "acme".into(),
        crate::config::NamedProviderConfig {
            models: vec![crate::config::NamedProviderModelConfig {
                id: "glm-5.3".into(),
                reasoning: Some(true),
                reasoning_efforts: vec!["low".into(), "high".into(), "max".into()],
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    assert_eq!(
        named_profile_reasoning_efforts(&config, Some("openai-compatible:acme"), Some("glm-5.3")),
        Some(vec!["low", "high", "max", "swarm"]),
    );
}

#[test]
fn named_profile_gpt_terra_uses_openai_effort_vocabulary() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "acme".into(),
        crate::config::NamedProviderConfig {
            models: vec![crate::config::NamedProviderModelConfig {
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
        },
    );
    assert_eq!(
        named_profile_reasoning_efforts(
            &config,
            Some("openai-compatible:acme"),
            Some("gpt-5.6-terra"),
        ),
        Some(vec![
            "none", "low", "medium", "high", "xhigh", "max", "swarm",
        ]),
    );
}

#[test]
fn named_compatible_profile_disables_effort_for_model_with_reasoning_off() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(true),
            models: vec![crate::config::NamedProviderModelConfig {
                id: "kimi-k3".into(),
                reasoning: Some(false),
                ..Default::default()
            }],
            ..Default::default()
        },
    );

    assert_eq!(
        named_profile_reasoning_efforts(&config, Some("openai-compatible:custom"), Some("kimi-k3")),
        Some(Vec::new()),
    );
}

#[test]
fn named_compatible_profile_respects_explicit_effort_disable() {
    let mut config = crate::config::Config::default();
    config.providers.insert(
        "custom".into(),
        crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(false),
            ..Default::default()
        },
    );

    assert_eq!(
        named_profile_reasoning_efforts(&config, Some("openai-compatible:custom"), Some("kimi-k3")),
        Some(Vec::new()),
    );
}

#[test]
fn unconfigured_named_profile_preserves_existing_inference() {
    assert_eq!(
        named_profile_reasoning_efforts(
            &crate::config::Config::default(),
            Some("openai-compatible:missing"),
            Some("kimi-k3")
        ),
        None,
    );
}

#[test]
fn conifer_profile_honors_both_reasoning_disables() {
    // Greptile #1689: conifer's unified levels ignored explicit disables.
    let levels = |profile| {
        let mut config = crate::config::Config::default();
        config.providers.insert("conifer".into(), profile);
        named_profile_reasoning_efforts(&config, Some("conifer"), Some("grok-4.6")).unwrap()
    };
    assert!(
        levels(crate::config::NamedProviderConfig {
            models: vec![crate::config::NamedProviderModelConfig {
                id: "grok-4.6".into(),
                reasoning: Some(false),
                ..Default::default()
            }],
            ..Default::default()
        })
        .is_empty()
    );
    assert!(
        levels(crate::config::NamedProviderConfig {
            supports_reasoning_effort: Some(false),
            ..Default::default()
        })
        .is_empty()
    );
}

#[test]
fn swarm_effort_display_labels_use_configured_root_and_preserve_modes() {
    for (level, title) in [
        ("none", "None"),
        ("minimal", "Minimal"),
        ("low", "Low"),
        ("medium", "Medium"),
        ("high", "High"),
        ("xhigh", "xHigh"),
        ("max", "Max"),
    ] {
        assert_eq!(
            effort_display_label_with_root("swarm", Some(level)),
            format!("Swarm ({title} + parallel agents) [Beta]")
        );
        assert_eq!(effort_display_label_with_root("high", Some(level)), "High");
    }
}

#[test]
fn swarm_effort_display_labels_default_to_low() {
    assert_eq!(
        effort_display_label_with_root("swarm", None),
        "Swarm (Low + parallel agents) [Beta]"
    );
    assert_eq!(effort_display_label("swarm-deep"), "swarm-deep");
    assert_eq!(effort_display_label("high"), "High");
    assert_eq!(effort_display_label("future"), "future");
}
