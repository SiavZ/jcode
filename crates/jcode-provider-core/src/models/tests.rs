// Purpose: Exercise bundled flagship ordering, family recognition, aliases and provider-specific context precedence.
// Invariants: Custom endpoints and future Claude generations must honor applicable catalog overrides while verified native limits stay pinned.
// Outbound module/file tree:
// crates/jcode-provider-core/src/models/tests.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/models/context.rs
// └── crates/jcode-provider-core/src/models/offline.rs
use super::*;

#[test]
fn newest_claude_is_listed_first_and_is_the_default() {
    assert_eq!(ALL_CLAUDE_MODELS.first().copied(), Some("claude-opus-5-6"));
    assert_eq!(DEFAULT_CLAUDE_MODEL, "claude-opus-5-6");
    assert!(ALL_CLAUDE_MODELS.contains(&"claude-opus-5"));
    assert!(ALL_CLAUDE_MODELS.contains(&DEFAULT_CLAUDE_MODEL));
    assert!(!ALL_CLAUDE_MODELS.contains(&"claude-opus-5-6[1m]"));
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-5-6", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        ALL_OPENAI_MODELS.first().copied(),
        Some(DEFAULT_OPENAI_MODEL)
    );
}

/// Regression: a live Claude model missing from the bundled list has no
/// Claude OAuth/API route until the account catalog has been fetched, so
/// the picker could only offer it through some other provider that lists
/// the same id (a user picking Fable 5.2 landed on an OpenAI-compatible
/// endpoint instead of their Claude subscription).
#[test]
fn bundled_claude_list_covers_live_generations() {
    for model in [
        "claude-opus-5-5",
        "claude-fable-5-2",
        "claude-sonnet-5-6",
        "claude-sonnet-5-5",
        "claude-haiku-5-5",
    ] {
        assert!(ALL_CLAUDE_MODELS.contains(&model), "{model} missing");
        assert_eq!(provider_for_model(model), Some("claude"), "{model}");
        assert_eq!(
            context_limit_for_model_with_provider(model, Some("claude")),
            Some(1_000_000),
            "{model}"
        );
        assert_eq!(
            crate::anthropic::anthropic_max_output_tokens(model),
            128_000,
            "{model}"
        );
    }
    let position = |model: &str| ALL_CLAUDE_MODELS.iter().position(|m| *m == model);
    assert!(position("claude-fable-5-2") < position("claude-fable-5-1"));
}

#[test]
fn bare_k3_resolves_globally_to_one_million_context() {
    // Global resolution path used by the TUI meter and compaction budget (#577).
    assert_eq!(context_limit_for_model("k3"), Some(1_048_576));
}

#[test]
fn glm_53_family_resolves_to_one_million_context() {
    for model in [
        "glm-5.3",
        "glm-5.3-flash",
        "glm-5.3-flashx",
        "zai-org/glm-5.3",
        "glm-53",
        "glm-5p3-flash",
    ] {
        assert_eq!(
            open_weight_family_context_limit(model),
            Some(1_000_000),
            "unexpected context limit for {model}"
        );
    }
    assert_eq!(open_weight_family_context_limit("glm-5.1"), Some(200_000));
}

#[test]
fn kimi_k3_family_resolves_to_one_million_context() {
    // Kimi Code serves K3 under the bare id `k3` (see #577).
    assert_eq!(open_weight_family_context_limit("k3"), Some(1_048_576));
    assert_eq!(
        open_weight_family_context_limit("moonshotai/kimi-k3"),
        Some(1_048_576)
    );
    assert_eq!(open_weight_family_context_limit("k3-256k"), Some(262_144));
    // The K2 family keeps its 256K window.
    assert_eq!(
        open_weight_family_context_limit("moonshotai/kimi-k2"),
        Some(262_144)
    );
}

#[test]
fn celeris_family_resolves_to_131k_context() {
    assert_eq!(open_weight_family_context_limit("celeris-1"), Some(131_072));
}

#[test]
fn context_limit_handles_claude_1m_aliases() {
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-6[1m]", Some("claude")),
        Some(1_048_576)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-sonnet-4.6", Some("claude")),
        Some(200_000)
    );
}

/// Regression for upstream #1625: a custom OpenAI-compatible endpoint can
/// serve ids that carry another vendor's name, and the static Claude table was
/// returning before the configured limit was ever read. `anthropic/claude-sonnet-4`
/// behind an endpoint configured as `deepseek` resolved to 200K even with an
/// explicit 1M configured, contradicting the comment on `cached_context_limit`
/// and the README's `context_window` escape hatch.
#[test]
fn custom_endpoint_claude_named_id_honours_configured_window() {
    let one_m = Some(1_000_000);
    assert_eq!(
        context_limit_for_model_with_provider_and_cache(
            "anthropic/claude-sonnet-4",
            Some("deepseek"),
            |_| one_m,
        ),
        one_m,
        "a custom endpoint's own window must win over the static Claude table"
    );

    // A routing gateway still labels ids `vendor/model` and the static table
    // stays authoritative there, so this behaviour is deliberately unchanged.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache(
            "anthropic/claude-sonnet-4",
            Some("openrouter"),
            |_| one_m,
        ),
        Some(200_000)
    );

    // A plain unqualified Claude id on Anthropic keeps the static answer too.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("claude-sonnet-4", Some("claude"), |_| {
            one_m
        }),
        Some(200_000)
    );
}

/// With nothing configured the custom endpoint still falls back to the static
/// Claude value as a last resort, rather than reporting no limit at all.
#[test]
fn custom_endpoint_claude_named_id_still_falls_back_without_config() {
    assert_eq!(
        context_limit_for_model_with_provider_and_cache(
            "anthropic/claude-sonnet-4",
            Some("deepseek"),
            |_| None,
        ),
        Some(200_000)
    );
}

#[test]
fn context_limit_classifies_claude_by_context_mode() {
    // Native-1M: 1M by default, suffix is a no-op.
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-5", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-8", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-8[1m]", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-7", Some("claude")),
        Some(1_000_000)
    );
    // Opt-in 1M: 200K by default, 1M only via the [1m] suffix.
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-6", Some("claude")),
        Some(200_000)
    );
    // Standard: 200K, even though the live catalog over-advertises 1M for it.
    assert_eq!(
        context_limit_for_model_with_provider("claude-sonnet-4-5", Some("claude")),
        Some(200_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-5", Some("claude")),
        Some(200_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-haiku-4-5", Some("claude")),
        Some(200_000)
    );
}

#[test]
fn context_limit_classifies_retired_fable_as_native_1m() {
    // `claude-fable-5` is a native-1M flagship. Even though Anthropic retired
    // its public id, sessions pinned to it must report 1M, not the 200K
    // default that would result from falling through the known-model gate.
    assert_eq!(
        context_limit_for_model_with_provider("claude-fable-5", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-fable-5[1m]", Some("claude")),
        Some(1_000_000)
    );
}

#[test]
fn anthropic_context_mode_classifications() {
    use crate::anthropic::{AnthropicContextMode, anthropic_context_mode};
    assert_eq!(
        anthropic_context_mode("claude-opus-4-8"),
        AnthropicContextMode::Native1M
    );
    assert_eq!(
        anthropic_context_mode("claude-opus-4-8[1m]"),
        AnthropicContextMode::Native1M
    );
    assert_eq!(
        anthropic_context_mode("claude-opus-4-7"),
        AnthropicContextMode::Native1M
    );
    assert_eq!(
        anthropic_context_mode("claude-opus-4-6"),
        AnthropicContextMode::OptIn1M
    );
    // Sonnet 5 is native 1M: 1M is both the default and the maximum
    // (issue #450).
    assert_eq!(
        anthropic_context_mode("claude-sonnet-5"),
        AnthropicContextMode::Native1M
    );
    assert_eq!(
        anthropic_context_mode("claude-sonnet-5-20260701"),
        AnthropicContextMode::Native1M
    );
    assert_eq!(
        anthropic_context_mode("claude-sonnet-4-6"),
        AnthropicContextMode::OptIn1M
    );
    assert_eq!(
        anthropic_context_mode("claude-sonnet-4-5"),
        AnthropicContextMode::Standard
    );
    assert_eq!(
        anthropic_context_mode("claude-opus-4-5"),
        AnthropicContextMode::Standard
    );

    // Only opt-in models surface a [1m] picker alias.
    assert!(!anthropic_context_mode("claude-opus-4-8").exposes_1m_alias());
    assert!(anthropic_context_mode("claude-opus-4-6").exposes_1m_alias());
    assert!(!anthropic_context_mode("claude-sonnet-4-5").exposes_1m_alias());
}

/// Regression guard for the recurring "new model resolves to 200K" bug
/// shape (#450 Sonnet 5, #577 Kimi K3, #578 Opus 5). The point is not these
/// specific ids: it is that an *unreleased* future generation must never
/// fall back to `DEFAULT_CONTEXT_LIMIT` just because no one edited a list.
#[test]
fn future_claude_generations_do_not_fail_closed_at_the_default_limit() {
    for model in [
        "claude-opus-5",
        "claude-opus-6",
        "claude-sonnet-6",
        "claude-haiku-5",
        "claude-fable-5",
        "claude-fable-6",
        "claude-opus-7-20270101",
    ] {
        let limit = context_limit_for_model_with_provider(model, Some("claude"));
        assert!(
            limit.is_some_and(|limit| limit > DEFAULT_CONTEXT_LIMIT),
            "{model} fell back to the {DEFAULT_CONTEXT_LIMIT} default (got {limit:?})"
        );
    }
}

/// Verified 200K-capped generations must stay pinned, and must win over a
/// live catalog that over-advertises 1M for them.
#[test]
fn verified_claude_generations_stay_pinned_over_the_catalog() {
    for model in [
        "claude-sonnet-4-5",
        "claude-opus-4-5",
        "claude-haiku-4-5",
        "claude-sonnet-4-5-20250929",
    ] {
        assert_eq!(
            context_limit_for_model_with_provider_and_cache(model, Some("claude"), |_| Some(
                1_000_000
            )),
            Some(200_000),
            "{model} should stay pinned at 200K despite the catalog"
        );
    }
    // Native-1M verified generations stay at 1M.
    assert_eq!(
        context_limit_for_model_with_provider("claude-opus-4-8", Some("claude")),
        Some(1_000_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("claude-sonnet-5", Some("claude")),
        Some(1_000_000)
    );
}

/// For unverified (new) generations the live catalog/config wins over the
/// optimistic static guess.
#[test]
fn catalog_overrides_optimistic_guess_for_unverified_claude_generations() {
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("claude-opus-5", Some("claude"), |_| {
            Some(400_000)
        }),
        Some(400_000)
    );
}

/// Kimi Code serves its flagship under the bare id `k3` (issue #577).
#[test]
fn bare_kimi_ids_resolve_to_their_real_window() {
    assert_eq!(open_weight_family_context_limit("k3"), Some(1_048_576));
    assert_eq!(
        open_weight_family_context_limit("k3-turbo"),
        Some(1_048_576)
    );
    assert_eq!(open_weight_family_context_limit("kimi-k3"), Some(1_048_576));
    assert_eq!(open_weight_family_context_limit("k2"), Some(262_144));
    assert_eq!(
        open_weight_family_context_limit("kimi-k2-0905-preview"),
        Some(262_144)
    );
    // Unrelated ids that merely start with `k` must not be misread as Kimi.
    assert_eq!(open_weight_family_context_limit("kernel-model"), None);
    assert_eq!(open_weight_family_context_limit("gpt-4k"), None);
}

#[test]
fn context_limit_handles_copilot_hint() {
    assert_eq!(
        context_limit_for_model_with_provider("gpt-5.4", Some("copilot")),
        Some(128_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider("gemini-2.5-pro", Some("copilot")),
        Some(1_000_000)
    );
}

#[test]
fn context_limit_uses_cache_for_unknown_models() {
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("custom-model", None, |model| {
            (model == "custom-model").then_some(42_000)
        }),
        Some(42_000)
    );
}

#[test]
fn unknown_claude_model_prefers_catalog_limit_over_default() {
    // A future Claude id absent from the static override table must take the
    // live catalog's 1M value instead of falling back to 200K. See #578.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("claude-opus-6", Some("claude"), |model| {
            (model == "claude-opus-6").then_some(1_000_000)
        }),
        Some(1_000_000)
    );
}

#[test]
fn configured_context_window_overrides_gpt_family_fallback() {
    // Issue #541: a user-configured context_window for a GPT-named model
    // under a custom openai-compatible provider must beat the broad
    // gpt-5* fallbacks.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("gpt-5.4", None, |model| {
            (model == "gpt-5.4").then_some(1_050_000)
        }),
        Some(1_050_000)
    );
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("gpt-5.2-codex", None, |model| {
            (model == "gpt-5.2-codex").then_some(1_050_000)
        }),
        Some(1_050_000)
    );
    // Copilot provider limits still take precedence over the cache.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("gpt-5.4", Some("copilot"), |_| {
            Some(1_050_000)
        }),
        Some(128_000)
    );
    // Fallbacks still apply when no cached value exists.
    assert_eq!(
        context_limit_for_model_with_provider_and_cache("gpt-5.4", None, |_| None),
        Some(1_000_000)
    );
}

#[test]
fn normalizes_copilot_model_names() {
    assert_eq!(
        normalize_copilot_model_name("claude-opus-4.6"),
        Some("claude-opus-4-6")
    );
    assert_eq!(normalize_copilot_model_name("claude-opus-4-6"), None);
}

#[test]
fn classifies_api_only_pro_models() {
    assert!(is_openai_api_only_pro_model("gpt-5.5-pro"));
    assert!(is_openai_api_only_pro_model("gpt-5-pro"));
    assert!(is_openai_api_only_pro_model(" GPT-5.4-PRO "));
    // Dated snapshots of a pro model count too.
    assert!(is_openai_api_only_pro_model("gpt-5.5-pro-2026-04-23"));
    // Non-pro and near-miss ids do not.
    assert!(!is_openai_api_only_pro_model("gpt-5.5"));
    assert!(!is_openai_api_only_pro_model("gpt-5.6-sol"));
    assert!(!is_openai_api_only_pro_model(CHATGPT_WEB_MODEL));
    assert!(!is_openai_api_only_pro_model("gemini-2.5-pro"));
    // Every listed pro model classifies as pro.
    for pro in OPENAI_API_ONLY_PRO_MODELS {
        assert!(is_openai_api_only_pro_model(pro));
    }
}
