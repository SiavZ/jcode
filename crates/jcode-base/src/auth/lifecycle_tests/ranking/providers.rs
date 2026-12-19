// Purpose: Compare all catalog logins with the ranked provider set and check cheap-first model lists.
// Invariants: Require complete fixture coverage and consistent flagship selection across all ranked providers.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle_tests/ranking/providers.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/preferences.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── external: std [test]
use super::*;
use crate::auth::lifecycle::preferences::provider_preferred_model_orders;

/// The set of canonical provider ids whose post-login fallback must apply a
/// curated flagship-first order. These are the providers that expose
/// Claude/OpenAI models under their bare canonical ids and report no
/// `activated_model`, so a "cheap model first" catalog would otherwise
/// auto-select the wrong default. Kept here as the single source of truth
/// the exhaustive walk asserts against.
const RANKED_PROVIDER_IDS: &[&str] = &[
    "claude",
    "claude-api",
    "openai",
    "openai-api",
    "copilot",
    "cursor",
    "openrouter",
    "grok-build",
    "bedrock",
    "azure-openai",
    "gemini",
    "antigravity",
];
/// Exhaustive walk: every login provider descriptor is classified as ranked
/// (curated flagship order) or unranked (catalog order), and the
/// classification must exactly match RANKED_PROVIDER_IDS. This is the guard
/// that catches a newly added provider that proxies Claude/OpenAI models but
/// forgets to opt into the flagship-first fallback.
#[test]
fn post_auth_model_selection_classifies_every_login_provider() {
    let mut ranked_seen: std::collections::BTreeSet<String> = Default::default();
    for descriptor in crate::provider_catalog::login_providers() {
        let Some(provider_id) = normalized_auth_provider_id(Some(descriptor.id)) else {
            // AutoImport / non-runtime descriptors have no activation id.
            continue;
        };
        let activation = activation_for_provider_id(provider_id);
        let ranked = !provider_preferred_model_orders(&activation).is_empty();
        let expected = RANKED_PROVIDER_IDS.contains(&provider_id);
        assert_eq!(
            ranked, expected,
            "login provider `{}` (id `{}`) classified ranked={ranked}, expected {expected}; \
             if this is a new Claude/OpenAI-proxying provider add it to \
             provider_preferred_model_orders + RANKED_PROVIDER_IDS, otherwise leave it unranked",
            descriptor.id, provider_id
        );
        if ranked {
            ranked_seen.insert(provider_id.to_string());
        }
    }
    let expected_ranked: std::collections::BTreeSet<String> = RANKED_PROVIDER_IDS
        .iter()
        .map(|id| id.to_string())
        .collect();
    assert_eq!(
        ranked_seen, expected_ranked,
        "the ranked providers reachable from the login catalog drifted from RANKED_PROVIDER_IDS"
    );
}

/// Exhaustive walk: for every ranked provider, an adversarial catalog that
/// lists the cheapest model first must still auto-select the curated
/// flagship after login. This is the direct regression for the live
/// Anthropic API-key login that auto-selected Haiku instead of Opus.
#[test]
fn post_auth_model_selection_picks_flagship_for_every_ranked_provider() {
    // (provider_id, api_method, provider_display, cheap_first_routes, expected flagship)
    let cases: &[(&str, &str, &str, &[&str], &str)] = &[
        (
            "claude",
            "claude-oauth",
            "Anthropic",
            &["claude-haiku-4-5", "claude-sonnet-4-6", "claude-opus-4-8"],
            "claude-opus-4-8",
        ),
        (
            "claude-api",
            "claude-api",
            "Anthropic",
            &[
                "claude-haiku-4-5-20251001",
                "claude-sonnet-4-6",
                "claude-opus-4-8",
            ],
            "claude-opus-4-8",
        ),
        (
            "openai",
            "openai-oauth",
            "OpenAI",
            &["gpt-5-nano", "gpt-5.1", "gpt-5.5"],
            "gpt-5.5",
        ),
        (
            "openai-api",
            "openai-api-key",
            "OpenAI",
            &["gpt-5-mini", "gpt-5.1", "gpt-5.5"],
            "gpt-5.5",
        ),
        (
            // Copilot proxies Claude under canonical ids: Opus must beat Haiku.
            "copilot",
            "copilot",
            "Copilot",
            &["claude-haiku-4-5", "gpt-5.5", "claude-opus-4-8"],
            "claude-opus-4-8",
        ),
        (
            // Cursor likewise: an all-OpenAI catalog still picks the flagship.
            "cursor",
            "cursor",
            "Cursor",
            &["gpt-5-nano", "gpt-5.1", "gpt-5.5"],
            "gpt-5.5",
        ),
        (
            // Bedrock lists year-old Claude first; the curated order must
            // still pick Opus 4 over claude-3-5-sonnet. Bedrock ids carry the
            // vendor prefix + version tag, normalized away before ranking.
            "bedrock",
            "bedrock",
            "AWS Bedrock",
            &[
                "anthropic.claude-3-5-sonnet-20241022-v2:0",
                "anthropic.claude-3-5-haiku-20241022-v1:0",
                "anthropic.claude-sonnet-4-20250514-v1:0",
                "anthropic.claude-opus-4-20250514-v1:0",
            ],
            "anthropic.claude-opus-4-20250514-v1:0",
        ),
        (
            // Azure hosts the OpenAI family over the OpenRouter transport.
            "azure-openai",
            "openrouter",
            "Azure OpenAI",
            &["gpt-5-mini", "gpt-5.1", "gpt-5.5"],
            "gpt-5.5",
        ),
        (
            // Gemini's flagship tier is `pro`; a flash-first catalog must
            // still pick the strongest pro model.
            "gemini",
            "code-assist-oauth",
            "Google Gemini",
            &["gemini-2.5-flash", "gemini-2.5-pro", "gemini-3-pro-preview"],
            "gemini-3-pro-preview",
        ),
        (
            // Antigravity also serves Gemini models (https transport).
            "antigravity",
            "https",
            "Antigravity",
            &["gemini-2.5-flash", "gemini-2.5-pro", "gemini-3-pro-preview"],
            "gemini-3-pro-preview",
        ),
        (
            // OpenRouter lists Sonnet 4 (its old hardcoded default) first;
            // vendor-prefixed dotted Claude ids must still rank.
            "openrouter",
            "openrouter",
            "auto",
            &[
                "anthropic/claude-sonnet-4",
                "anthropic/claude-haiku-4.5",
                "anthropic/claude-opus-4.8",
            ],
            "anthropic/claude-opus-4.8",
        ),
        (
            // Grok Build: the code-specialized model must not win.
            "grok-build",
            "grok-build-acp",
            "Grok Build",
            &["grok-code-fast-1", "grok-4.5", "grok-4.6"],
            "grok-4.6",
        ),
    ];

    // Guard: the hand-written cases must cover every ranked provider, or the
    // "for_every_ranked_provider" claim silently rots when a new ranked
    // provider is added without a matching case.
    let covered: std::collections::BTreeSet<&str> =
        cases.iter().map(|(provider_id, ..)| *provider_id).collect();
    let expected_covered: std::collections::BTreeSet<&str> =
        RANKED_PROVIDER_IDS.iter().copied().collect();
    assert_eq!(
        covered, expected_covered,
        "flagship cases drifted from RANKED_PROVIDER_IDS; add a cheap-first case for any \
         newly ranked provider so its flagship selection is actually exercised"
    );

    for (provider_id, api_method, provider_display, models, expected) in cases {
        let activation = activation_for_provider_id(provider_id);
        let routes: Vec<ModelRoute> = models
            .iter()
            .map(|model| route(model, provider_display, api_method, true))
            .collect();
        assert_eq!(
            provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
            Some(*expected),
            "provider `{provider_id}` should auto-select flagship `{expected}` from a \
             cheap-first catalog, not the first route `{}`",
            models[0]
        );
    }
}

/// Copilot and Cursor proxy both families; the cross-family tie-break must prefer the
/// Claude flagship over the OpenAI flagship to mirror jcode's default model.
#[test]
fn preferred_model_for_provider_picks_newest_flagship_for_every_provider() {
    // Each case is a realistic id style for that provider, listed oldest /
    // cheapest first so plain catalog order would pick the wrong model.
    let cases: &[(&str, &[&str], &str)] = &[
        (
            "copilot",
            &[
                "claude-haiku-4.5",
                "claude-opus-4.6",
                "claude-opus-4.6-fast",
                "claude-opus-5.5",
            ],
            "claude-opus-5.5",
        ),
        (
            "claude",
            &[
                "claude-haiku-4-5-20251001",
                "claude-opus-4-6",
                "claude-opus-5-5",
            ],
            "claude-opus-5-5",
        ),
        (
            "anthropic-api",
            &["claude-haiku-4-5", "claude-opus-4-8", "claude-opus-5-5"],
            "claude-opus-5-5",
        ),
        (
            "openai",
            &["gpt-5.4-mini", "gpt-5.5", "gpt-6-astra"],
            "gpt-6-astra",
        ),
        (
            "openrouter",
            &[
                "anthropic/claude-sonnet-4",
                "anthropic/claude-opus-4.6",
                "anthropic/claude-opus-5.5",
                "openai/gpt-5.5",
            ],
            "anthropic/claude-opus-5.5",
        ),
        (
            "bedrock",
            &[
                "anthropic.claude-3-5-sonnet-20241022-v2:0",
                "us.anthropic.claude-opus-4-6-v1",
                "anthropic.claude-opus-5-20260101-v1:0",
            ],
            "anthropic.claude-opus-5-20260101-v1:0",
        ),
        (
            "grok-build",
            &["grok-code-fast-1", "grok-4.5", "grok-4.6", "grok-4.7"],
            "grok-4.7",
        ),
        (
            "gemini",
            &[
                "gemini-2.5-flash",
                "gemini-2.5-pro",
                "gemini-3.1-pro-preview",
            ],
            "gemini-3.1-pro-preview",
        ),
        (
            "antigravity",
            &[
                "gemini-3-flash",
                "claude-sonnet-4-6",
                "gemini-3.1-pro-low",
                "gemini-4-neon-high",
                "gemini-4-neon-low",
            ],
            "gemini-4-neon-low",
        ),
    ];
    for (provider, models, expected) in cases {
        assert_eq!(
            preferred_model_for_provider(provider, models).as_deref(),
            Some(*expected),
            "{provider} should default to its newest flagship"
        );
    }
}
