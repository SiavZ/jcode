// Purpose: Exercise credential route parsing and translation across provider aliases and API methods.
// Invariants: Bare provider names and explicit credential prefixes have distinct pinning semantics. Unknown tokens remain unresolved.
// Outbound module/file tree:
// crates/jcode-provider-core/src/auth_mode/tests.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// └── crates/jcode-provider-core/src/route_method.rs
use super::*;

const ALL_ROUTES: [AuthRoute; 4] = [
    AuthRoute::anthropic(AuthMode::Oauth),
    AuthRoute::anthropic(AuthMode::ApiKey),
    AuthRoute::openai(AuthMode::Oauth),
    AuthRoute::openai(AuthMode::ApiKey),
];

#[test]
fn every_vocabulary_string_round_trips_back_to_the_same_route() {
    for route in ALL_ROUTES {
        for token in [
            route.runtime_provider_key(),
            route.route_api_method(),
            route.model_prefix(),
            route.cli_provider_arg(),
            route.session_provider_key(),
        ] {
            assert_eq!(
                AuthRoute::parse(token),
                Some(route),
                "token {token:?} should parse back to {route:?}",
            );
            // Trailing-colon (model-prefix) form must parse identically.
            assert_eq!(
                AuthRoute::parse(&format!("{token}:")),
                Some(route),
                "token {token:?}: should parse back to {route:?}",
            );
        }
    }
}

#[test]
fn parse_is_case_and_whitespace_insensitive() {
    assert_eq!(
        AuthRoute::parse("  Claude-OAuth "),
        Some(AuthRoute::anthropic(AuthMode::Oauth))
    );
    assert_eq!(
        AuthRoute::parse("ANTHROPIC-API-KEY"),
        Some(AuthRoute::anthropic(AuthMode::ApiKey))
    );
}

#[test]
fn bare_provider_aliases_pin_oauth() {
    assert_eq!(
        AuthRoute::parse("claude").map(|r| r.mode),
        Some(AuthMode::Oauth)
    );
    assert_eq!(
        AuthRoute::parse("anthropic").map(|r| r.mode),
        Some(AuthMode::Oauth)
    );
    assert_eq!(
        AuthRoute::parse("openai").map(|r| r.mode),
        Some(AuthMode::Oauth)
    );
}

#[test]
fn cross_vocabulary_aliases_resolve_consistently() {
    // The whole point: route-vocabulary strings and runtime-env strings for
    // the same concept resolve to the same structured route.
    for (a, b) in [
        ("claude", "claude-oauth"),
        ("claude-api", "anthropic-api-key"),
        ("openai", "openai-oauth"),
        ("openai-api", "openai-api-key"),
    ] {
        assert_eq!(
            AuthRoute::parse(a),
            AuthRoute::parse(b),
            "{a:?} and {b:?} must resolve to the same route",
        );
    }
}

#[test]
fn non_dual_and_unknown_tokens_are_none() {
    for token in [
        "",
        "openrouter",
        "copilot",
        "gemini",
        "bedrock",
        "jcode",
        "nonsense",
    ] {
        assert_eq!(AuthRoute::parse(token), None, "{token:?} must be None");
    }
}

#[test]
fn explicit_credential_prefix_ignores_bare_provider_aliases() {
    // Bare provider prefixes route without pinning a credential.
    for token in ["claude", "claude:", "anthropic:", "openai", "openai:"] {
        assert_eq!(
            AuthRoute::parse_explicit_credential_prefix(token),
            None,
            "{token:?} must not pin a credential",
        );
    }
    // Explicit credential prefixes still pin.
    assert_eq!(
        AuthRoute::parse_explicit_credential_prefix("claude-oauth:"),
        Some(AuthRoute::anthropic(AuthMode::Oauth))
    );
    assert_eq!(
        AuthRoute::parse_explicit_credential_prefix("claude-api:"),
        Some(AuthRoute::anthropic(AuthMode::ApiKey))
    );
    assert_eq!(
        AuthRoute::parse_explicit_credential_prefix("openai-oauth:"),
        Some(AuthRoute::openai(AuthMode::Oauth))
    );
    assert_eq!(
        AuthRoute::parse_explicit_credential_prefix("openai-api:"),
        Some(AuthRoute::openai(AuthMode::ApiKey))
    );
}

#[test]
fn pinned_mode_only_matches_its_own_provider() {
    assert_eq!(
        pinned_mode_for(DualAuthProvider::Anthropic, Some("claude-api")),
        Some(AuthMode::ApiKey)
    );
    // A pin for the *other* dual-auth provider is "auto" here.
    assert_eq!(
        pinned_mode_for(DualAuthProvider::Anthropic, Some("openai")),
        None
    );
    assert_eq!(
        pinned_mode_for(DualAuthProvider::OpenAI, Some("claude")),
        None
    );
    assert_eq!(pinned_mode_for(DualAuthProvider::OpenAI, None), None);
}

#[test]
fn resolved_credential_mapping() {
    assert_eq!(
        AuthMode::Oauth.resolved_credential(),
        ResolvedCredential::Oauth
    );
    assert_eq!(
        AuthMode::ApiKey.resolved_credential(),
        ResolvedCredential::ApiKey
    );
}

#[test]
fn route_api_method_round_trips_through_model_route_api_method() {
    use crate::ModelRouteApiMethod;
    // The route-vocabulary parser (`ModelRouteApiMethod`) must agree with the
    // canonical auth-mode parser for every dual-auth route, so routing and
    // billing never disagree about OAuth-vs-API-key.
    for route in ALL_ROUTES {
        let parsed = ModelRouteApiMethod::parse(route.route_api_method());
        assert_eq!(
            parsed,
            ModelRouteApiMethod::from_auth_route(route),
            "route {route:?} api_method must round-trip through ModelRouteApiMethod",
        );
        // And every alias vocabulary maps to the same ModelRouteApiMethod.
        for token in [
            route.runtime_provider_key(),
            route.model_prefix(),
            route.cli_provider_arg(),
            route.session_provider_key(),
        ] {
            assert_eq!(
                ModelRouteApiMethod::parse(token),
                parsed,
                "token {token:?} must map to the same ModelRouteApiMethod as {route:?}",
            );
        }
    }
}
