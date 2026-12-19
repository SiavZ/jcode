// Purpose: Check same-model, sibling and cross-provider fallback selection under credential and availability failures.
// Invariants: No candidate may rediscover the current route or reuse a credential excluded by the options.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fallback_pick/tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// └── crates/jcode-provider-core/src/model_catalog.rs
use super::*;

fn route(model: &str, provider: &str, api_method: &str, available: bool) -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

#[test]
fn prefers_same_model_oauth_when_api_key_broken() {
    // The user's exact case: active Claude API-key route is broken, but the
    // same Claude model is reachable via an OAuth login.
    let routes = vec![
        route("claude-sonnet-4", "Anthropic", "claude-api", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
        route("gpt-5", "OpenAI", "openai-oauth", true),
    ];
    let pick = pick_next_fallback_route(&routes, "claude-sonnet-4", "Anthropic", "claude-api")
        .expect("a fallback should exist");
    assert_eq!(routes[pick].api_method, "claude-oauth");
    assert_eq!(routes[pick].model, "claude-sonnet-4");
}

#[test]
fn falls_back_to_same_provider_sibling_model() {
    let routes = vec![
        route("claude-opus-4", "Anthropic", "claude-oauth", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
    ];
    // Active opus route failed and has no alternate method; offer the
    // sibling Anthropic model rather than jumping providers.
    let pick = pick_next_fallback_route(&routes, "claude-opus-4", "Anthropic", "claude-oauth")
        .expect("a fallback should exist");
    assert_eq!(routes[pick].model, "claude-sonnet-4");
    assert_eq!(routes[pick].provider, "Anthropic");
}

#[test]
fn falls_back_cross_provider_as_last_resort() {
    let routes = vec![
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
        route("gpt-5", "OpenAI", "openai-oauth", true),
    ];
    let pick = pick_next_fallback_route(&routes, "claude-sonnet-4", "Anthropic", "claude-oauth")
        .expect("a fallback should exist");
    assert_eq!(routes[pick].provider, "OpenAI");
}

#[test]
fn skips_unavailable_routes() {
    let routes = vec![
        route("claude-sonnet-4", "Anthropic", "claude-api", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", false),
        route("gpt-5", "OpenAI", "openai-oauth", false),
    ];
    // The only same-model alt is unavailable and the cross-provider option
    // is unavailable too, so there is nothing to offer.
    assert!(
        pick_next_fallback_route(&routes, "claude-sonnet-4", "Anthropic", "claude-api").is_none()
    );
}

#[test]
fn returns_none_when_only_current_route_exists() {
    let routes = vec![route("gpt-5", "OpenAI", "openai-oauth", true)];
    assert!(pick_next_fallback_route(&routes, "gpt-5", "OpenAI", "openai-oauth").is_none());
}

#[test]
fn cross_provider_prefers_oauth_over_api_key() {
    let routes = vec![
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
        route("gpt-5", "OpenAI", "openai-api", true),
        route("gpt-5", "OpenAI", "openai-oauth", true),
    ];
    let pick = pick_next_fallback_route(&routes, "claude-sonnet-4", "Anthropic", "claude-oauth")
        .expect("a fallback should exist");
    assert_eq!(routes[pick].provider, "OpenAI");
    assert_eq!(routes[pick].api_method, "openai-oauth");
}

#[test]
fn unknown_method_never_offers_same_model_same_provider() {
    // Remote session without route bookkeeping: the failed api_method is
    // unknown, so a same-model/same-provider route could be the exact
    // failed route and must not be offered.
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai-oauth", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
    ];
    let pick = pick_next_fallback_route(&routes, "gpt-5.5", "OpenAI", "")
        .expect("a fallback should exist");
    assert_eq!(routes[pick].provider, "Anthropic");
}

#[test]
fn credential_failure_skips_sibling_models_on_same_credential() {
    // The user's exact case: an expired OpenAI OAuth session. Every OpenAI
    // OAuth model is equally broken, so offer another provider instead of
    // a sibling model behind the same dead login.
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai-oauth", true),
        route("gpt-5.4", "OpenAI", "openai-oauth", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
    ];
    let options = FallbackPickOptions {
        credential_failure: true,
    };
    let pick = pick_next_fallback_route_with_options(
        &routes,
        "gpt-5.5",
        "OpenAI",
        "openai-oauth",
        options,
    )
    .expect("a fallback should exist");
    assert_eq!(routes[pick].provider, "Anthropic");
}

#[test]
fn credential_failure_still_offers_other_method_same_provider() {
    // A broken OAuth session does not implicate the API key: same-model
    // different-method remains the best offer.
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai-oauth", true),
        route("gpt-5.5", "OpenAI", "openai-api", true),
    ];
    let options = FallbackPickOptions {
        credential_failure: true,
    };
    let pick = pick_next_fallback_route_with_options(
        &routes,
        "gpt-5.5",
        "OpenAI",
        "openai-oauth",
        options,
    )
    .expect("a fallback should exist");
    assert_eq!(routes[pick].api_method, "openai-api");
}

#[test]
fn credential_failure_with_unknown_method_skips_whole_provider() {
    // Unknown failed method + credential failure: any same-provider route
    // could share the broken credential, so hop providers.
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai-oauth", true),
        route("gpt-5.5", "OpenAI", "openai-api", true),
        route("gpt-5.4", "OpenAI", "openai-oauth", true),
        route("claude-sonnet-4", "Anthropic", "claude-oauth", true),
    ];
    let options = FallbackPickOptions {
        credential_failure: true,
    };
    let pick = pick_next_fallback_route_with_options(&routes, "gpt-5.5", "OpenAI", "", options)
        .expect("a fallback should exist");
    assert_eq!(routes[pick].provider, "Anthropic");
}

#[test]
fn classifies_credential_failures() {
    assert!(error_looks_like_credential_failure(
        "Claude OAuth refresh token was previously rejected by Anthropic and cannot be refreshed. Run `jcode login --provider claude` to mint a fresh token."
    ));
    assert!(error_looks_like_credential_failure(
        "OpenAI token refresh failed; run /login to re-authenticate: refresh_token_invalidated"
    ));
    assert!(error_looks_like_credential_failure(
        "Your session has ended. Please log in again."
    ));
    assert!(error_looks_like_credential_failure(
        "Anthropic API error (401 Unauthorized): authentication_error invalid x-api-key"
    ));
    // Observed auth-failure wave: expired OAuth + revoked refresh token.
    // The wave detector depends on these exact shapes classifying true.
    assert!(error_looks_like_credential_failure(
        "task failed: Anthropic API error (401 Unauthorized)"
    ));
    assert!(error_looks_like_credential_failure(
        "invalid_grant: refresh token invalid"
    ));
    assert!(error_looks_like_credential_failure(
        "provider returned Unauthorized"
    ));
    assert!(!error_looks_like_credential_failure(
        "429 rate limit exceeded, retry after 30s"
    ));
    assert!(!error_looks_like_credential_failure(
        "500 internal server error"
    ));
}
