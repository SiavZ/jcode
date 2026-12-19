// Purpose: Compare bucketed deduplication against the quadratic reference across fuzzy compatible-profile collisions.
// Invariants: Order and content must agree with the reference. Different named profiles retain independent routes.
// Outbound module/file tree:
// crates/jcode-provider-core/src/selection/dedupe_tests.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// └── crates/jcode-provider-core/src/selection.rs
use super::*;

#[test]
fn dedupes_model_routes_by_route_identity() {
    let routes = vec![
        ModelRoute {
            catalog_metadata: None,
            model: "m".to_string(),
            provider: "p".to_string(),
            api_method: "a".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "m".to_string(),
            provider: "p".to_string(),
            api_method: "a".to_string(),
            available: false,
            detail: "duplicate".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "m".to_string(),
            provider: "p".to_string(),
            api_method: "b".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        },
    ];

    let deduped = dedupe_model_routes(routes);
    assert_eq!(deduped.len(), 2);
    assert_eq!(deduped[0].detail, "");
}

#[test]
fn dedupes_openai_compatible_generic_and_profile_aliases() {
    let routes = vec![
        ModelRoute {
            catalog_metadata: None,
            model: "qwen".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible".to_string(),
            available: true,
            detail: "generic transport".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "qwen".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible:cerebras".to_string(),
            available: true,
            detail: "profile transport".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "qwen".to_string(),
            provider: "OtherDirect".to_string(),
            api_method: "openai-compatible:other".to_string(),
            available: true,
            detail: "different provider".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "qwen".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible:cerebras-alt".to_string(),
            available: true,
            detail: "distinct profile route".to_string(),
            usage: None,
            cheapness: None,
        },
    ];

    let deduped = dedupe_model_routes(routes);
    assert_eq!(deduped.len(), 3);
    let cerebras = deduped
        .iter()
        .find(|route| route.provider == "Cerebras")
        .expect("Cerebras route remains");
    assert_eq!(cerebras.api_method, "openai-compatible:cerebras");
    assert_eq!(cerebras.detail, "profile transport");
    assert!(deduped.iter().any(|route| {
        route.provider == "Cerebras" && route.api_method == "openai-compatible:cerebras-alt"
    }));
}

/// State-space equivalence: the bucketed O(n) dedupe must produce exactly
/// the same output (content and order) as the original O(n^2) reference for
/// a pseudo-random mix of providers/models/api-methods, including the fuzzy
/// generic-vs-profile openai-compatible collisions.
#[test]
fn bucketed_dedupe_matches_reference() {
    let providers = ["Anthropic", "OpenAI", "Cerebras", "auto"];
    let models = ["m1", "m2", "m3", "qwen", "claude-x"];
    let api_methods = [
        "claude-oauth",
        "claude-api",
        "openrouter",
        "openai-compatible",
        "openai-compatible:cerebras",
        "openai-compatible:other",
    ];

    // Deterministic pseudo-random stream, dense enough to hit every
    // provider/model/api-method combination and repeated duplicates.
    let mut seed = 0x9e37_79b9_u64;
    let mut routes = Vec::new();
    for i in 0..600 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let p = providers[(seed >> 7) as usize % providers.len()];
        let m = models[(seed >> 17) as usize % models.len()];
        let a = api_methods[(seed >> 27) as usize % api_methods.len()];
        routes.push(ModelRoute {
            catalog_metadata: None,
            model: m.to_string(),
            provider: p.to_string(),
            api_method: a.to_string(),
            available: seed & 1 == 0,
            detail: format!("route-{i}"),
            usage: None,
            cheapness: None,
        });
    }

    let expected = dedupe_model_routes_reference(routes.clone());
    let actual = dedupe_model_routes(routes);
    assert_eq!(actual, expected);
}
