// Purpose: Check default families, unlisted releases, credential precedence and promoted model choices.
// Invariants: Preserve provider-specific preferences and distinguish the OAuth and API variants of the selected account.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle_tests/ranking/defaults.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/ranking.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// └── external: std [test]
use super::*;

#[test]
fn antigravity_defaults_to_gemini_4_neon_low_over_gemini_3_and_other_neon_efforts() {
    assert_eq!(
        default_model_for_provider("antigravity"),
        Some("gemini-4-neon-low")
    );

    let activation = activation_for_provider_id("antigravity");
    let routes = vec![
        route("gemini-3-flash", "Antigravity", "https", true),
        route("gemini-3.1-pro", "Antigravity", "https", true),
        route("gemini-3.5-pro", "Antigravity", "https", true),
        route("gemini-4-neon-high", "Antigravity", "https", true),
        route("gemini-4-neon-low", "Antigravity", "https", true),
    ];
    assert_eq!(
        provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
        Some("gemini-4-neon-low"),
        "Antigravity OAuth should pick gemini-4-neon-low when advertised, not Gemini 3 or higher Neon efforts"
    );
}

#[test]
fn preferred_model_for_provider_auto_promotes_unlisted_releases() {
    assert_eq!(
        preferred_model_for_provider(
            "openrouter",
            &["anthropic/claude-opus-5.5", "anthropic/claude-opus-6"]
        )
        .as_deref(),
        Some("anthropic/claude-opus-6")
    );
    assert_eq!(
        preferred_model_for_provider("grok-build", &["grok-4.7", "grok-5"]).as_deref(),
        Some("grok-5")
    );
    assert_eq!(
        preferred_model_for_provider("grok-build", &["grok-4.7", "grok-code-fast-9"]).as_deref(),
        Some("grok-4.7"),
        "specialized variants must not self-promote"
    );
}

#[test]
fn preferred_model_for_provider_unknown_provider_defers_to_caller() {
    assert_eq!(
        preferred_model_for_provider("some-local-llm", &["a", "b"]),
        None
    );
}

/// Copilot proxies both families; the cross-family tie-break must prefer the
/// Claude flagship over the OpenAI flagship to mirror jcode's default model.
#[test]
fn post_auth_model_selection_copilot_prefers_claude_family_over_openai() {
    let activation = activation_for_provider_id("copilot");
    let routes = vec![
        route("gpt-5.5", "Copilot", "copilot", true),
        route("claude-opus-4-8", "Copilot", "copilot", true),
    ];
    assert_eq!(
        provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
        Some("claude-opus-4-8"),
        "copilot tie-break should prefer the Claude flagship family first"
    );
}

#[test]
fn onboarding_frontier_provider_preference_matrix() {
    use crate::auth::{AuthState, AuthStatus, ProviderAuth};

    let none = AuthStatus::default();
    assert_eq!(preferred_frontier_auth_provider(&none), None);

    let openai_api = AuthStatus {
        openai: AuthState::Available,
        openai_has_api_key: true,
        ..AuthStatus::default()
    };
    assert_eq!(
        preferred_frontier_auth_provider(&openai_api),
        Some("openai-api")
    );

    let anthropic_api = AuthStatus {
        anthropic: ProviderAuth {
            state: AuthState::Available,
            has_api_key: true,
            ..ProviderAuth::default()
        },
        ..AuthStatus::default()
    };
    assert_eq!(
        preferred_frontier_auth_provider(&anthropic_api),
        Some("claude-api")
    );

    let both_oauth = AuthStatus {
        openai: AuthState::Available,
        openai_has_oauth: true,
        openai_oauth_state: AuthState::Available,
        anthropic: ProviderAuth {
            state: AuthState::Available,
            has_oauth: true,
            oauth_state: AuthState::Available,
            ..ProviderAuth::default()
        },
        ..AuthStatus::default()
    };
    assert_eq!(
        preferred_frontier_auth_provider(&both_oauth),
        Some("claude"),
        "Claude is the quality-first default when both frontier providers work"
    );

    let openai_api_and_oauth = AuthStatus {
        openai: AuthState::Available,
        openai_has_oauth: true,
        openai_oauth_state: AuthState::Available,
        openai_has_api_key: true,
        ..AuthStatus::default()
    };
    assert_eq!(
        preferred_frontier_auth_provider(&openai_api_and_oauth),
        Some("openai"),
        "OAuth is preferred over an API key within one provider family"
    );
}

#[test]
fn named_future_openai_flagships_beat_bundled_defaults_in_every_catalog_order() {
    for future in ["gpt-6.2-astra", "gpt-42.7-aurora", "gpt-6.10-horizon"] {
        for models in [vec!["gpt-6.1-sol", future], vec![future, "gpt-6.1-sol"]] {
            assert_eq!(
                preferred_model_for_provider("openai", &models).as_deref(),
                Some(future),
            );
            let routes: Vec<_> = models
                .iter()
                .map(|model| route(model, "OpenAI", "openai-oauth@fox", true))
                .collect();
            let selected = globally_preferred_default_route(&routes).unwrap();
            assert_eq!(selected.model, future);
            assert_eq!(selected.api_method, "openai-oauth@fox");
        }
    }
}

#[test]
fn named_frontier_promotion_preserves_explicit_models_and_excludes_specialists() {
    let activation = activation_for_provider_id("openai");
    let routes = vec![
        route("gpt-6.1-sol", "OpenAI", "openai", true),
        route("gpt-6.2-astra", "OpenAI", "openai", true),
    ];
    assert_eq!(
        provider_model_to_select_after_auth_with_configured_default(
            &activation,
            Some("gpt-6.1-sol"),
            None,
            &routes,
        )
        .as_deref(),
        Some("gpt-6.1-sol"),
    );
    for specialist in [
        "gpt-99-astra-mini",
        "gpt-99-aurora-codex",
        "gpt-99-pro",
        "gpt-99-spark",
    ] {
        assert_eq!(
            preferred_model_for_provider("openai", &["gpt-6.1-sol", specialist]).as_deref(),
            Some("gpt-6.1-sol"),
            "specialist {specialist} is not a newer general flagship",
        );
    }
    let unavailable = vec![
        route("gpt-6.1-sol", "OpenAI", "openai", true),
        route("gpt-6.2-astra", "OpenAI", "openai", false),
    ];
    assert_eq!(
        globally_preferred_default_route(&unavailable)
            .unwrap()
            .model,
        "gpt-6.1-sol"
    );
}
