// Purpose: Compare ranking and fallback choices for future GPT releases, alternate accounts and explicit pool order.
// Invariants: Numeric generations respect availability and the supplied pool order. Unknown names gain no automatic promotion.
// Outbound module/file tree:
// crates/jcode-provider-core/src/fallback_pick/unified_rank_tests.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// └── crates/jcode-provider-core/src/model_catalog.rs
use super::*;

fn route(model: &str, api_method: &str) -> ModelRoute {
    let provider = if model.starts_with("claude") {
        "Anthropic"
    } else {
        "OpenAI"
    };
    ModelRoute {
        catalog_metadata: Default::default(),
        model: model.into(),
        provider: provider.into(),
        api_method: api_method.into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    }
}

#[test]
fn serverless_fallback_skips_failed_vault_identity_not_other_login() {
    let routes = [
        route("claude-opus", "claude-oauth@work"),
        route("claude-other", "claude-oauth@work"),
        route("claude-opus", "claude-oauth@home"),
    ];
    let options = FallbackPickOptions {
        credential_failure: error_looks_like_credential_failure(
            "selected serverless account is cooling down",
        ),
    };
    assert_eq!(
        rank_fallback_routes(
            &routes,
            "claude-opus",
            "serverless",
            "claude-oauth@work",
            options,
            &[]
        ),
        vec![2]
    );
}

#[test]
fn discovered_future_frontier_wins_in_both_fallback_paths() {
    // These models need not exist in the bundled arrays. Routes represent
    // the live discovery output consumed by the TUI and server.
    for future in [
        "gpt-6.3-astra",
        "gpt-6.2-astra",
        "gpt-42.7-aurora",
        "openai/gpt-42.7-aurora",
    ] {
        let routes = vec![
            route("gpt-6.1-sol", "openai-oauth@fox"),
            route(future, "openai-oauth@fox"),
        ];
        let ranked = rank_fallback_routes(
            &routes,
            "gemini-4-neon-low",
            "Antigravity",
            "https",
            FallbackPickOptions::default(),
            &["openai:fox".into()],
        );
        assert_eq!(ranked, vec![1, 0], "{future}");
        assert_eq!(
            pick_next_fallback_route(&routes, "gemini-4-neon-low", "Antigravity", "https",),
            Some(1),
            "{future}"
        );
    }
}

#[test]
fn serverless_keeps_astra_on_the_next_account_when_available() {
    let mut routes = vec![
        route("gpt-6.3-astra", "openai-oauth@spent"),
        route("gpt-6.1-sol", "openai-oauth@fox"),
        route("gpt-6.3-astra", "openai-oauth@fox"),
    ];
    let rank = |routes: &[ModelRoute]| {
        rank_fallback_routes(
            routes,
            "gpt-6.3-astra",
            "serverless",
            "openai-oauth@spent",
            FallbackPickOptions {
                credential_failure: true,
            },
            &["openai:fox".into()],
        )
    };
    assert_eq!(rank(&routes), vec![2, 1]);
    routes[2].available = false;
    assert_eq!(rank(&routes), vec![1]);
}

#[test]
fn discovered_generation_is_numeric_and_respects_availability_and_pool_order() {
    let mut routes = vec![
        route("gpt-6.2-astra", "openai-oauth@fox"),
        route("gpt-6.10-aurora", "openai-oauth@fox"),
        route("gpt-99.1-aurora", "openai-oauth@otter"),
        route("gpt-98.1-aurora", "openai-oauth@fox"),
    ];
    routes[3].available = false;
    let ranked = rank_fallback_routes(
        &routes,
        "gemini-4-neon-low",
        "Antigravity",
        "https",
        FallbackPickOptions::default(),
        &["openai:fox".into(), "openai:otter".into()],
    );
    assert_eq!(ranked, vec![1, 0, 2]);
}

#[test]
fn unknown_models_are_not_unconditionally_promoted() {
    let flagship = model_generation_rank("gpt-6.1-sol");
    for model in [
        "gpt-99-mini",
        "gpt-99-nano",
        "gpt-99-codex-spark",
        "gpt-99-audio",
        "gpt-99-image",
        "gpt-99[web]",
        "gpt-latest",
        "gpt-4.1-unknown",
        "arbitrary-future-model",
        "gpt-999999999999999999999",
    ] {
        assert!(model_generation_rank(model) > flagship, "{model}");
    }
    assert_eq!(
        model_generation_rank(" OpenAI/GPT-6.2-Astra-20261201[1m] "),
        model_generation_rank("gpt-6.2-astra")
    );
}

#[test]
fn pool_order_then_newest_generation() {
    let routes = vec![
        route("gpt-6.1-sol", "openai-api"),
        route("claude-fable-5", "claude-oauth@claude-fox"),
        route("claude-opus-5-5", "claude-oauth@claude-fox"),
        route("claude-opus-5-5", "claude-oauth@claude-otter"),
    ];
    let pool: Vec<String> = ["claude:claude-fox", "claude:claude-otter", "openai-api"]
        .map(String::from)
        .into();
    let ranked = rank_fallback_routes(
        &routes,
        "gpt-6.1-sol",
        "OpenAI",
        "openai-oauth@openai-fox",
        FallbackPickOptions::default(),
        &pool,
    );
    assert_eq!(ranked, vec![2, 1, 3, 0]);
}
