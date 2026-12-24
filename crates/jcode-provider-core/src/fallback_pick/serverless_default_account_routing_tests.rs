// Purpose: Check that a spent serverless default moves to a named account of the same provider.
// Invariants: The named account outranks the other provider even when the credential itself failed.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fallback_pick/serverless_default_account_routing_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// └── crates/jcode-provider-core/src/model_catalog.rs
use super::*;

#[test]
fn spent_serverless_default_routes_to_named_same_provider_account() {
    let route = |model: &str, provider: &str, method: &str| ModelRoute {
        model: model.to_string(),
        provider: provider.to_string(),
        api_method: method.to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
        catalog_metadata: None,
    };
    let routes = vec![
        route(
            "claude-opus-5-5",
            "Claude (claude-otter)",
            "claude-oauth@claude-otter",
        ),
        route(
            "gpt-6.3-astra",
            "OpenAI (openai-otter)",
            "openai-oauth@openai-otter",
        ),
    ];
    let pool = vec![
        "openai:openai-otter".to_string(),
        "claude:claude-otter".to_string(),
    ];
    let ranked = rank_fallback_routes(
        &routes,
        "gpt-6.3-astra",
        "serverless",
        "openai-oauth",
        FallbackPickOptions {
            credential_failure: true,
        },
        &pool,
    );
    assert_eq!(ranked.first(), Some(&1));
}
