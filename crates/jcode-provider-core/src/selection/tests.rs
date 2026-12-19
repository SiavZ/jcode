// Purpose: Check provider aliases, resume arguments, startup priority, fallback order and runtime prefix stripping.
// Invariants: Claude Code remains distinct from native Claude and stripping must leave prefixes belonging to other providers untouched.
// Outbound module/file tree:
// crates/jcode-provider-core/src/selection/tests.rs
// ├── crates/jcode-provider-core/src/selection.rs
// └── crates/jcode-provider-core/src/selection/identity.rs
use super::*;

#[test]
fn parses_provider_hints() {
    assert_eq!(
        parse_provider_hint("Anthropic"),
        Some(ActiveProvider::Claude)
    );
    assert_eq!(parse_provider_hint("openai"), Some(ActiveProvider::OpenAI));
    assert_eq!(parse_provider_hint("unknown"), None);
}

#[test]
fn cli_provider_arg_translates_runtime_keys() {
    // Anthropic API key (the regression: this is NOT a valid --provider
    // value verbatim; it must map to `anthropic-api`).
    assert_eq!(
        cli_provider_arg_for_session_key("anthropic-api-key"),
        Some("anthropic-api")
    );
    assert_eq!(
        cli_provider_arg_for_session_key("claude-api"),
        Some("anthropic-api")
    );
    // Anthropic OAuth -> claude.
    assert_eq!(
        cli_provider_arg_for_session_key("claude-oauth"),
        Some("claude")
    );
    assert_eq!(cli_provider_arg_for_session_key("claude"), Some("claude"));
    // OpenAI variants.
    assert_eq!(
        cli_provider_arg_for_session_key("openai-oauth"),
        Some("openai")
    );
    assert_eq!(
        cli_provider_arg_for_session_key("openai-api-key"),
        Some("openai-api")
    );
    // Passthrough providers.
    assert_eq!(
        cli_provider_arg_for_session_key("openrouter"),
        Some("openrouter")
    );
    assert_eq!(cli_provider_arg_for_session_key("copilot"), Some("copilot"));
    assert_eq!(cli_provider_arg_for_session_key("gemini"), Some("gemini"));
    assert_eq!(cli_provider_arg_for_session_key("bedrock"), Some("bedrock"));
    assert_eq!(
        cli_provider_arg_for_session_key("grok-build"),
        Some("grok-build")
    );
    assert_eq!(
        cli_provider_arg_for_session_key("grok-build-acp"),
        Some("grok-build")
    );
    // Case-insensitive and whitespace tolerant.
    assert_eq!(
        cli_provider_arg_for_session_key("  Anthropic-API-Key "),
        Some("anthropic-api")
    );
    // Profile-scoped openai-compatible keys have no clean standalone CLI
    // value, so we omit the flag and let the persisted session route.
    assert_eq!(
        cli_provider_arg_for_session_key("openai-compatible:zai"),
        None
    );
    assert_eq!(cli_provider_arg_for_session_key("openai-compatible"), None);
    assert_eq!(cli_provider_arg_for_session_key("remote-catalog"), None);
    assert_eq!(cli_provider_arg_for_session_key("current"), None);
    assert_eq!(cli_provider_arg_for_session_key("totally-unknown"), None);
}

#[test]
fn claude_code_is_distinct_from_native_claude() {
    assert_eq!(
        cli_provider_arg_for_session_key("claude-code"),
        Some("claude-code")
    );
    assert_eq!(
        cli_provider_arg_for_session_key("claude-code:personal"),
        Some("claude-code")
    );
    assert_eq!(
        explicit_model_provider_prefix("claude-code:claude-opus-4-8"),
        Some((
            ActiveProvider::ClaudeCode,
            "claude-code:",
            "claude-opus-4-8"
        ))
    );
    assert_eq!(
        explicit_model_provider_prefix("claude:claude-opus-4-8"),
        Some((ActiveProvider::Claude, "claude:", "claude-opus-4-8"))
    );
    assert_eq!(
        parse_provider_hint("claude-code"),
        Some(ActiveProvider::ClaudeCode)
    );
    assert_eq!(provider_key(ActiveProvider::ClaudeCode), "claude-code");
    assert_eq!(
        provider_from_model_key("claude-code"),
        Some(ActiveProvider::ClaudeCode)
    );
    // Opt-in only: never a fallback target for other providers.
    for provider in [
        ActiveProvider::Claude,
        ActiveProvider::OpenAI,
        ActiveProvider::Copilot,
        ActiveProvider::Antigravity,
        ActiveProvider::Gemini,
        ActiveProvider::Cursor,
        ActiveProvider::Bedrock,
        ActiveProvider::OpenRouter,
    ] {
        assert!(!fallback_sequence(provider).contains(&ActiveProvider::ClaudeCode));
    }
    assert!(!fallback_sequence(ActiveProvider::ClaudeCode).contains(&ActiveProvider::Claude));
    assert_eq!(
        auto_default_provider(ProviderAvailability {
            claude_code: true,
            ..Default::default()
        }),
        ActiveProvider::Claude
    );
}

#[test]
fn parses_model_provider_prefixes() {
    assert_eq!(
        provider_from_model_key("gemini"),
        Some(ActiveProvider::Gemini)
    );
    assert_eq!(provider_from_model_key("missing"), None);

    for (raw, expected_provider, expected_prefix, expected_model) in [
        (
            "claude-api:sonnet",
            ActiveProvider::Claude,
            "claude-api:",
            "sonnet",
        ),
        (
            "claude-oauth:sonnet",
            ActiveProvider::Claude,
            "claude-oauth:",
            "sonnet",
        ),
        ("claude:sonnet", ActiveProvider::Claude, "claude:", "sonnet"),
        (
            "anthropic:sonnet",
            ActiveProvider::Claude,
            "anthropic:",
            "sonnet",
        ),
        ("openai:gpt-5", ActiveProvider::OpenAI, "openai:", "gpt-5"),
        (
            "openai-oauth:gpt-5",
            ActiveProvider::OpenAI,
            "openai-oauth:",
            "gpt-5",
        ),
        (
            "openai-api:gpt-5",
            ActiveProvider::OpenAI,
            "openai-api:",
            "gpt-5",
        ),
        (
            "anthropic-api:claude-opus-5-5",
            ActiveProvider::Claude,
            "anthropic-api:",
            "claude-opus-5-5",
        ),
        (
            "copilot:gpt-5",
            ActiveProvider::Copilot,
            "copilot:",
            "gpt-5",
        ),
        (
            "antigravity:default",
            ActiveProvider::Antigravity,
            "antigravity:",
            "default",
        ),
        (
            "gemini:gemini-2.5-pro",
            ActiveProvider::Gemini,
            "gemini:",
            "gemini-2.5-pro",
        ),
        (
            "cursor:composer-1.5",
            ActiveProvider::Cursor,
            "cursor:",
            "composer-1.5",
        ),
        (
            "bedrock:anthropic.claude",
            ActiveProvider::Bedrock,
            "bedrock:",
            "anthropic.claude",
        ),
        (
            "openrouter:meta/llama",
            ActiveProvider::OpenRouter,
            "openrouter:",
            "meta/llama",
        ),
    ] {
        let (provider, prefix, model) = explicit_model_provider_prefix(raw).unwrap();
        assert_eq!(provider, expected_provider, "{raw}");
        assert_eq!(prefix, expected_prefix, "{raw}");
        assert_eq!(model, expected_model, "{raw}");
    }
    assert_eq!(explicit_model_provider_prefix("unknown:sonnet"), None);
}

#[test]
fn auto_default_prefers_configured_gemini_to_cli_presence() {
    let mut available = ProviderAvailability {
        antigravity: true,
        ..ProviderAvailability::default()
    };
    assert_eq!(
        auto_default_provider(available),
        ActiveProvider::Antigravity
    );
    available.gemini = true;
    assert_eq!(auto_default_provider(available), ActiveProvider::Gemini);
}

#[test]
fn auto_default_prefers_copilot_zero_mode() {
    let provider = auto_default_provider(ProviderAvailability {
        openai: true,
        copilot: true,
        copilot_premium_zero: true,
        ..ProviderAvailability::default()
    });
    assert_eq!(provider, ActiveProvider::Copilot);
}

#[test]
fn auto_default_prefers_claude_when_both_frontier_providers_are_available() {
    let provider = auto_default_provider(ProviderAvailability {
        openai: true,
        claude: true,
        ..ProviderAvailability::default()
    });
    assert_eq!(provider, ActiveProvider::Claude);
}

#[test]
fn fallback_sequence_keeps_active_first() {
    let sequence = fallback_sequence(ActiveProvider::OpenRouter);
    assert_eq!(sequence.first(), Some(&ActiveProvider::OpenRouter));
    assert!(sequence.contains(&ActiveProvider::Claude));
    assert!(sequence.contains(&ActiveProvider::Cursor));
}

/// Regression: `--provider antigravity` (and the other direct runtimes)
/// hand `Provider::set_model` a routing spec like
/// `antigravity:gemini-3-flash` on session restore. Storing that verbatim
/// made every resumed turn request a model whose id carried our prefix, and
/// the backend answered HTTP 404 "Requested entity was not found." So turn
/// 1 of a session worked and turn 2 always failed, for every model.
#[test]
fn strip_own_model_prefix_covers_the_routing_spec_state_space() {
    // (case, input, own prefix) -> stored model id
    let cases: [(&str, &str, &str, &str); 9] = [
        (
            "own prefix is stripped",
            "antigravity:gemini-3-flash",
            "antigravity:",
            "gemini-3-flash",
        ),
        (
            "bare id is unchanged",
            "gemini-3-flash",
            "antigravity:",
            "gemini-3-flash",
        ),
        (
            "surrounding whitespace is trimmed",
            "  antigravity:gemini-3-flash  ",
            "antigravity:",
            "gemini-3-flash",
        ),
        (
            "whitespace after the prefix is trimmed",
            "antigravity: gemini-3-flash",
            "antigravity:",
            "gemini-3-flash",
        ),
        (
            "only one level of our own prefix is peeled",
            "antigravity:antigravity:gemini-3-flash",
            "antigravity:",
            "antigravity:gemini-3-flash",
        ),
        (
            "a foreign prefix is a routing error and stays visible",
            "openrouter:gemini-3-flash",
            "antigravity:",
            "openrouter:gemini-3-flash",
        ),
        (
            "model ids containing a colon are otherwise untouched",
            "some:model",
            "antigravity:",
            "some:model",
        ),
        (
            "gemini runtime",
            "gemini:gemini-2.5-pro",
            "gemini:",
            "gemini-2.5-pro",
        ),
        ("copilot runtime", "copilot:gpt-5", "copilot:", "gpt-5"),
    ];

    for (case, input, own_prefix, expected) in cases {
        assert_eq!(
            strip_own_model_prefix(input, own_prefix),
            expected,
            "{case}"
        );
    }
}

/// A prefix-only spec must not silently become a valid empty model id; the
/// runtimes rely on the emptiness check to reject it.
#[test]
fn strip_own_model_prefix_leaves_prefix_only_input_empty() {
    assert_eq!(strip_own_model_prefix("antigravity:", "antigravity:"), "");
    assert_eq!(
        strip_own_model_prefix("antigravity:   ", "antigravity:"),
        ""
    );
    assert_eq!(strip_own_model_prefix("   ", "antigravity:"), "");
}
