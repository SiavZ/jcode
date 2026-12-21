// Purpose: Verify provider defaults, distinct effort levels and sibling-model inference for Antigravity.
// Invariants: Claude levels track model capabilities and providers with different max semantics keep distinct ladders.
// Outbound module/file tree:
// crates/jcode-provider-core/src/reasoning/tests.rs
// └── crates/jcode-provider-core/src/reasoning.rs
use super::*;

#[test]
fn provider_ladders_preserve_distinct_max_semantics() {
    assert_eq!(
        inferred_reasoning_efforts(Some("openai"), Some("gpt-5.4")),
        OPENAI_SELECTABLE_EFFORTS
    );
    assert!(OPENAI_SELECTABLE_EFFORTS.contains(&"max"));
    assert!(OPENAI_SELECTABLE_EFFORTS.contains(&"minimal"));
    assert!(OPENROUTER_SELECTABLE_EFFORTS.contains(&"minimal"));
    assert!(!OPENROUTER_SELECTABLE_EFFORTS.contains(&"max"));
    assert!(DEEPSEEK_SELECTABLE_EFFORTS.contains(&"max"));
    assert_eq!(
        inferred_reasoning_efforts(Some("openai-compatible:custom"), Some("gpt-5.6")),
        OPENAI_SELECTABLE_EFFORTS,
        "direct OpenAI-compatible runtimes use the OpenAI reasoning_effort vocabulary"
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("VSLLM"), Some("claude-sonnet-4-6")),
        OPENAI_SELECTABLE_EFFORTS,
        "VSLLM exposes its OpenAI-compatible reasoning_effort ladder even for non-OpenAI model IDs"
    );
}

#[test]
fn default_effort_reports_documented_provider_defaults() {
    assert_eq!(
        default_reasoning_effort(Some("openai"), Some("openai:gpt-6.3-astra-20261201")),
        Some("persistent")
    );
    assert_eq!(
        default_reasoning_effort(Some("OpenCode Go"), Some("opencode-go:deepseek-v4.1-flash")),
        Some("high"),
        "DeepSeek thinking mode defaults to high, not medium (#2127)"
    );
    assert_eq!(
        default_reasoning_effort(Some("deepseek"), Some("deepseek-v4-pro")),
        Some("high")
    );
    assert_eq!(
        default_reasoning_effort(Some("openai"), Some("gpt-5.4")),
        Some("medium")
    );
    assert_eq!(
        default_reasoning_effort(Some("openai"), Some("gpt-5-pro")),
        Some("high")
    );
    assert_eq!(
        default_reasoning_effort(Some("openrouter"), Some("deepseek/deepseek-v4-pro")),
        None,
        "OpenRouter upstream defaults are unknown"
    );
    assert_eq!(
        default_reasoning_effort(Some("anthropic"), Some("claude-sonnet-4-6")),
        None
    );
    assert_eq!(default_reasoning_effort(None, None), None);
}

#[test]
fn zai_and_glm_identities_expose_openai_efforts() {
    assert_eq!(
        inferred_reasoning_efforts(Some("Z.AI"), Some("glm-5.3")),
        OPENAI_SELECTABLE_EFFORTS
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("openai-compatible:zai"), Some("glm-5.3-flash")),
        OPENAI_SELECTABLE_EFFORTS
    );
}

#[test]
fn anthropic_ladder_comes_from_model_capabilities() {
    assert_eq!(
        inferred_reasoning_efforts(Some("anthropic"), Some("claude-sonnet-4-6")),
        vec!["none", "low", "medium", "high", "max", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("anthropic"), Some("claude-opus-4-7")),
        vec!["none", "low", "medium", "high", "xhigh", "max", "swarm"]
    );
}

#[test]
fn antigravity_splits_and_discovers_sibling_effort_ladders() {
    assert_eq!(
        split_antigravity_model_effort("gemini-4-neon-low"),
        Some(("gemini-4-neon", "low"))
    );
    assert_eq!(
        split_antigravity_model_effort("antigravity:gemini-4-neon-xhigh"),
        Some(("gemini-4-neon", "xhigh"))
    );
    assert_eq!(
        split_antigravity_model_effort("gemini-4-hydrogen-tiered-xhigh"),
        Some(("gemini-4-hydrogen-tiered", "xhigh"))
    );
    assert_eq!(
        split_antigravity_model_effort("claude-opus-5-5-medium"),
        Some(("claude-opus-5-5", "medium"))
    );
    assert_eq!(split_antigravity_model_effort("gemini-3-flash"), None);
    assert_eq!(
        split_antigravity_model_effort("gemini-4-carbon-disabled"),
        None
    );

    let catalog = [
        "gemini-4-neon-low",
        "gemini-4-neon-medium",
        "gemini-4-neon-high",
        "gemini-4-neon-xhigh",
        "gemini-4-hydrogen-tiered-high",
        "gemini-4-hydrogen-tiered-xhigh",
        "claude-opus-5-5-low",
        "claude-opus-5-5-medium",
        "claude-opus-5-5-high",
        "gpt-oss-120b-medium",
        "gemini-3-flash",
        "gemini-5-future-low",
        "gemini-5-future-xhigh",
    ];
    assert_eq!(
        antigravity_efforts_from_catalog("gemini-4-neon-low", catalog),
        vec!["low", "medium", "high", "xhigh", "swarm"]
    );
    assert_eq!(
        antigravity_efforts_from_catalog("gemini-4-hydrogen-tiered-high", catalog),
        vec!["high", "xhigh", "swarm"]
    );
    assert_eq!(
        antigravity_efforts_from_catalog("claude-opus-5-5-low", catalog),
        vec!["low", "medium", "high", "swarm"]
    );
    assert_eq!(
        antigravity_efforts_from_catalog("gemini-5-future-low", catalog),
        vec!["low", "xhigh", "swarm"]
    );
    assert!(antigravity_efforts_from_catalog("gpt-oss-120b-medium", catalog).is_empty());
    assert!(antigravity_efforts_from_catalog("gemini-3-flash", catalog).is_empty());

    // Provider inference checks Antigravity before Anthropic/OpenAI model prefixes.
    assert_eq!(
        inferred_reasoning_efforts(Some("antigravity"), Some("gemini-4-neon-low")),
        vec!["low", "medium", "high", "xhigh", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("antigravity"), Some("claude-opus-5-5-low")),
        vec!["low", "medium", "high", "swarm"]
    );
    assert_eq!(
        inferred_reasoning_efforts(Some("antigravity"), Some("gemini-3.1-pro-low")),
        vec!["low", "high", "swarm"]
    );
    assert!(
        inferred_reasoning_efforts(Some("antigravity"), Some("gpt-oss-120b-medium")).is_empty()
    );
    assert!(inferred_reasoning_efforts(Some("antigravity"), Some("gemini-3-flash")).is_empty());
}
