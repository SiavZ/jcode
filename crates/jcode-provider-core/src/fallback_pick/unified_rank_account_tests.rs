// Purpose: Verify pool keys and credential exclusions for named OAuth accounts, profiles and Antigravity transports.
// Invariants: A spent account leaves other saved logins eligible and generic ACP methods need a provider label to identify Antigravity.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fallback_pick/unified_rank_account_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// └── crates/jcode-provider-core/src/model_catalog.rs
use super::*;

#[test]
fn spent_account_does_not_exclude_sibling_account() {
    let routes = vec![ModelRoute {
        catalog_metadata: Default::default(),
        model: "claude-opus-5-5".into(),
        provider: "Anthropic".into(),
        api_method: "claude-oauth@claude-otter".into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }];
    let ranked = rank_fallback_routes(
        &routes,
        "claude-opus-5-5",
        "Anthropic",
        "claude-oauth@claude-fox",
        FallbackPickOptions {
            credential_failure: true,
        },
        &["claude:claude-fox".into(), "claude:claude-otter".into()],
    );
    assert_eq!(ranked, vec![0]);
}

#[test]
fn route_pool_key_maps_transport_methods_to_account_pool_keys() {
    assert_eq!(route_pool_key("https").as_deref(), Some("antigravity"));
    assert_eq!(
        route_pool_key("code-assist-oauth").as_deref(),
        Some("gemini")
    );
    assert_eq!(
        route_pool_key("jcode-subscription").as_deref(),
        Some("jcode")
    );
    assert_eq!(
        route_pool_key("grok-build-acp").as_deref(),
        Some("grok-build")
    );
    assert_eq!(
        route_pool_key("openai-compatible:zai").as_deref(),
        Some("zai")
    );
    assert_eq!(route_pool_key("remote-catalog"), None);
    // #2543: Antigravity's official ACP transport shares the pool member
    // of its legacy `https` routes; a generic ACP agent does not.
    for method in ["acp", "cli", "https"] {
        assert_eq!(
            route_pool_key_for_provider(method, "Antigravity").as_deref(),
            Some("antigravity")
        );
    }
    assert_eq!(
        route_pool_key_for_provider("acp", "Other Agent").as_deref(),
        Some("acp")
    );
}

#[test]
fn antigravity_route_respects_pool_priority_and_excludes_sibling_on_quota() {
    // `https` is the legacy transport, `acp` the official agy runtime (#2543).
    for method in ["https", "acp"] {
        let routes = vec![
            ModelRoute {
                catalog_metadata: None,
                model: "gemini-4-neon-high".into(),
                provider: "Antigravity".into(),
                api_method: method.into(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            ModelRoute {
                catalog_metadata: None,
                model: "claude-opus-5-5".into(),
                provider: "Anthropic".into(),
                api_method: "claude-oauth@claude-otter".into(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ];
        // Failing on Antigravity quota excludes sibling Antigravity models and picks next pool member.
        let ranked = rank_fallback_routes(
            &routes,
            "gemini-4-neon-low",
            "Antigravity",
            method,
            FallbackPickOptions {
                credential_failure: true,
            },
            &["antigravity".into(), "claude:claude-otter".into()],
        );
        assert_eq!(ranked, vec![1], "{method}");

        // Failing on OpenAI picks priority-0 Antigravity before priority-1 Claude.
        let ranked_from_openai = rank_fallback_routes(
            &routes,
            "gpt-5.4",
            "OpenAI",
            "openai-oauth@openai-otter",
            FallbackPickOptions {
                credential_failure: true,
            },
            &["antigravity".into(), "claude:claude-otter".into()],
        );
        assert_eq!(ranked_from_openai, vec![0, 1], "{method}");
    }
}
