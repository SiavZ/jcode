// Purpose: Verify canonical aliases, unique IDs and numeric and named login selection.
// Invariants: Preserve the expected CLI order and reject duplicate or conflicting aliases.
// Outbound module/file tree:
// crates/jcode-provider-metadata/src/tests/selection.rs
// └── crates/jcode-provider-metadata/src/lib.rs
use super::*;

#[test]
fn matrix_login_provider_aliases_resolve_to_canonical_ids() {
    assert_eq!(
        resolve_login_provider("subscription").map(|provider| provider.id),
        Some("jcode")
    );
    assert_eq!(
        resolve_login_provider("anthropic").map(|provider| provider.id),
        Some("claude")
    );
    assert_eq!(
        resolve_login_provider("opencodego").map(|provider| provider.id),
        Some("opencode-go")
    );
    assert_eq!(
        resolve_login_provider("z.ai").map(|provider| provider.id),
        Some("zai")
    );
    assert_eq!(
        resolve_login_provider("zhipu").map(|provider| provider.id),
        Some("zai")
    );
    assert_eq!(
        resolve_login_provider("kimi").map(|provider| provider.id),
        Some("kimi")
    );
    assert_eq!(
        resolve_login_provider("kimi-for-coding").map(|provider| provider.id),
        Some("kimi")
    );
    assert_eq!(
        resolve_login_provider("compat").map(|provider| provider.id),
        Some("openai-compatible")
    );
    assert_eq!(
        resolve_login_provider("aoai").map(|provider| provider.id),
        Some("azure")
    );
    assert_eq!(
        resolve_login_provider("cerberascode").map(|provider| provider.id),
        Some("cerebras")
    );
    assert_eq!(
        resolve_login_provider("bailian").map(|provider| provider.id),
        Some("alibaba-coding-plan")
    );
    assert_eq!(
        resolve_login_provider("302.ai").map(|provider| provider.id),
        Some("302ai")
    );
    assert_eq!(
        resolve_login_provider("hf").map(|provider| provider.id),
        Some("huggingface")
    );
    assert_eq!(
        resolve_login_provider("moonshot").map(|provider| provider.id),
        Some("moonshotai")
    );
    assert_eq!(
        resolve_login_provider("mistralai").map(|provider| provider.id),
        Some("mistral")
    );
    assert_eq!(
        resolve_login_provider("pplx").map(|provider| provider.id),
        Some("perplexity")
    );
    assert_eq!(
        resolve_login_provider("together").map(|provider| provider.id),
        Some("togetherai")
    );
    assert_eq!(
        resolve_login_provider("deep-infra").map(|provider| provider.id),
        Some("deepinfra")
    );
    assert_eq!(
        resolve_login_provider("fireworks.ai").map(|provider| provider.id),
        Some("fireworks")
    );
    assert_eq!(
        resolve_login_provider("minimax-ai").map(|provider| provider.id),
        Some("minimax")
    );
    assert_eq!(
        resolve_login_provider("grok").map(|provider| provider.id),
        Some("xai")
    );
    assert_eq!(
        resolve_login_provider("lm-studio").map(|provider| provider.id),
        Some("lmstudio")
    );
    assert_eq!(
        resolve_login_provider("gmail").map(|provider| provider.id),
        Some("google")
    );
}

#[test]
fn matrix_login_provider_ids_and_aliases_are_unique() {
    let mut seen = HashSet::new();
    for provider in login_providers() {
        assert!(
            seen.insert(provider.id),
            "duplicate login provider identifier: {}",
            provider.id
        );
        for alias in provider.aliases {
            assert!(
                seen.insert(*alias),
                "duplicate login provider alias: {}",
                alias
            );
        }
    }
}

#[test]
fn matrix_tui_login_selection_supports_numbers_and_names() {
    let providers = tui_login_providers();
    assert_eq!(
        resolve_login_selection("1", &providers).map(|provider| provider.id),
        Some("auto-import")
    );
    assert_eq!(
        resolve_login_selection("2", &providers).map(|provider| provider.id),
        Some("claude")
    );
    // `anthropic-api` sits at 3 (between claude and openai), shifting the
    // rest of the list down one slot relative to the pre-May-2026 order.
    assert_eq!(
        resolve_login_selection("3", &providers).map(|provider| provider.id),
        Some("anthropic-api")
    );
    assert_eq!(
        resolve_login_selection("7", &providers).map(|provider| provider.id),
        Some("bedrock")
    );
    assert_eq!(
        resolve_login_selection("compat", &providers).map(|provider| provider.id),
        Some("openai-compatible")
    );
    assert!(resolve_login_selection("google", &providers).is_none());
}

#[test]
fn matrix_cli_login_selection_preserves_existing_order() {
    let providers = cli_login_providers();
    assert_eq!(
        resolve_login_selection("1", &providers).map(|provider| provider.id),
        Some("auto-import")
    );
    // `anthropic-api` at 3 shifted everything after it down one slot.
    assert_eq!(
        resolve_login_selection("3", &providers).map(|provider| provider.id),
        Some("anthropic-api")
    );
    assert_eq!(
        resolve_login_selection("5", &providers).map(|provider| provider.id),
        Some("jcode")
    );
    assert_eq!(
        resolve_login_selection("6", &providers).map(|provider| provider.id),
        Some("copilot")
    );
    assert_eq!(
        resolve_login_selection("7", &providers).map(|provider| provider.id),
        Some("openrouter")
    );
    assert_eq!(
        resolve_login_selection("8", &providers).map(|provider| provider.id),
        Some("bedrock")
    );
    assert_eq!(
        resolve_login_selection("9", &providers).map(|provider| provider.id),
        Some("azure")
    );
    assert_eq!(
        resolve_login_selection("bedrock", &providers).map(|provider| provider.id),
        Some("bedrock")
    );
}
