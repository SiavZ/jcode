// Purpose: Exercise legacy cache decoding, age checks and provider allowlists.
// Invariants: Reject invalid route metadata and retain only the exact active exception to a filter.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/catalog_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_matching.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_catalog_validation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn remote_model_catalog_cache_keeps_flattened_legacy_schema() {
    let cache: RemoteModelCatalogCache = serde_json::from_value(serde_json::json!({
        "version": 1,
        "provider_name": "OpenAI",
        "provider_model": "gpt-5.5",
        "available_models": ["gpt-5.5"],
        "model_routes": [{
            "model": "gpt-5.5",
            "provider": "OpenAI",
            "api_method": "openai-oauth",
            "available": true,
            "detail": "OAuth"
        }],
        "observed_at_unix_secs": 123,
    }))
    .expect("legacy flattened remote cache should deserialize");

    assert_eq!(cache.snapshot.provider_name.as_deref(), Some("OpenAI"));
    assert_eq!(cache.snapshot.provider_model.as_deref(), Some("gpt-5.5"));
    assert_eq!(cache.snapshot.available_models, ["gpt-5.5"]);
    assert_eq!(cache.snapshot.model_routes.len(), 1);
    assert!(cache.origin.is_empty());
    assert_eq!(
        cache.snapshot.model_routes[0].api_method_kind(),
        crate::provider::ModelRouteApiMethod::OpenAIOAuth
    );

    let serialized = serde_json::to_value(&cache).expect("cache should serialize");
    assert_eq!(serialized["provider_name"], "OpenAI");
    assert!(serialized.get("snapshot").is_none());
}

#[test]
fn remote_model_catalog_cache_rejects_stale_and_future_timestamps() {
    let snapshot = jcode_provider_core::ModelCatalogSnapshot::new(
        Some("OpenAI".to_string()),
        Some("gpt-5.5".to_string()),
        vec!["gpt-5.5".to_string()],
        vec![model_route("gpt-5.5", "OpenAI", "openai-oauth")],
    );
    let now = REMOTE_MODEL_CATALOG_CACHE_MAX_AGE_SECS + 10_000;
    let mut cache = RemoteModelCatalogCache {
        version: REMOTE_MODEL_CATALOG_CACHE_VERSION,
        origin: remote_model_catalog_cache_origin(),
        snapshot,
        observed_at_unix_secs: now,
    };

    assert!(remote_model_catalog_cache_is_fresh(&cache, now));
    cache.observed_at_unix_secs = now - REMOTE_MODEL_CATALOG_CACHE_MAX_AGE_SECS - 1;
    assert!(!remote_model_catalog_cache_is_fresh(&cache, now));
    cache.observed_at_unix_secs = now + 5 * 60 + 1;
    assert!(!remote_model_catalog_cache_is_fresh(&cache, now));
}

#[test]
fn remote_model_catalog_cache_rejects_forged_or_oversized_routes() {
    let safe_snapshot = jcode_provider_core::ModelCatalogSnapshot::new(
        Some("AWS Bedrock".to_string()),
        Some("us.anthropic.claude-sonnet-4-6".to_string()),
        vec!["us.anthropic.claude-sonnet-4-6".to_string()],
        vec![model_route(
            "us.anthropic.claude-sonnet-4-6",
            "AWS Bedrock",
            "bedrock",
        )],
    );
    assert!(remote_model_catalog_snapshot_is_safe(&safe_snapshot));

    let mut acp = safe_snapshot.clone();
    acp.model_routes[0] = model_route("gemini-future", "Antigravity", "acp");
    assert!(remote_model_catalog_snapshot_is_safe(&acp));
    acp.model_routes[0].provider = "Unknown".into();
    assert!(!remote_model_catalog_snapshot_is_safe(&acp));

    let mut forged = safe_snapshot.clone();
    forged.model_routes[0].api_method = "shell:steal-credentials".to_string();
    assert!(!remote_model_catalog_snapshot_is_safe(&forged));

    let mut control = safe_snapshot.clone();
    control.model_routes[0].provider = "AWS Bedrock\nOpenAI".to_string();
    assert!(!remote_model_catalog_snapshot_is_safe(&control));

    let mut oversized = safe_snapshot;
    oversized.model_routes[0].detail = "x".repeat(REMOTE_MODEL_CATALOG_MAX_DETAIL_BYTES + 1);
    assert!(!remote_model_catalog_snapshot_is_safe(&oversized));
}

#[test]
fn route_effort_support_covers_effort_capable_runtimes_only() {
    assert!(route_supports_reasoning_effort("claude-oauth"));
    assert!(route_supports_reasoning_effort("claude-api"));
    assert!(route_supports_reasoning_effort("openai-oauth"));
    assert!(route_supports_reasoning_effort("openai-api-key"));
    assert!(route_supports_reasoning_effort("openrouter"));
    assert!(!route_supports_reasoning_effort(
        "openai-compatible:llamacpp"
    ));
    assert!(!route_supports_reasoning_effort("openai-compatible:zai"));
    assert!(!route_supports_reasoning_effort("copilot"));
    assert!(!route_supports_reasoning_effort("bedrock"));
    assert!(!route_supports_reasoning_effort("https"));
    assert!(!route_supports_reasoning_effort("openai-compatible"));
    assert!(!route_supports_reasoning_effort("remote-catalog"));
    assert!(!route_supports_reasoning_effort("current"));
}

#[test]
fn provider_allowlist_filters_routes_by_label_method_and_profile() {
    let routes = vec![
        model_route("gpt-5.5", "OpenAI", "openai-oauth"),
        model_route("claude-fable-5", "Anthropic", "claude-oauth"),
        model_route("qwen3-coder", "llama.cpp", "openai-compatible:llamacpp"),
        model_route("deepseek/deepseek-v4-pro", "auto", "openrouter"),
    ];

    // Provider label match (normalized: case/dots/spaces insensitive).
    let filtered = filter_routes_by_provider_allowlist(
        routes.clone(),
        Some(&["Llama.CPP".to_string()]),
        "unrelated-current",
        "OpenAI",
        None,
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].model, "qwen3-coder");

    // Bare openai-compatible profile id match.
    let filtered = filter_routes_by_provider_allowlist(
        routes.clone(),
        Some(&["llamacpp".to_string()]),
        "unrelated-current",
        "OpenAI",
        None,
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].provider, "llama.cpp");

    // Api-method match plus alias-aware provider label match.
    let filtered = filter_routes_by_provider_allowlist(
        routes.clone(),
        Some(&["claude-oauth".to_string(), "openrouter".to_string()]),
        "unrelated-current",
        "OpenAI",
        None,
    );
    let models: Vec<&str> = filtered.iter().map(|r| r.model.as_str()).collect();
    assert_eq!(models, ["claude-fable-5", "deepseek/deepseek-v4-pro"]);
}

#[test]
fn provider_allowlist_keeps_current_model_and_never_empties_picker() {
    let routes = vec![
        model_route("gpt-5.5", "OpenAI", "openai-oauth"),
        model_route("qwen3-coder", "llama.cpp", "openai-compatible:llamacpp"),
    ];

    // Current model's route survives even when its provider is filtered out.
    let filtered = filter_routes_by_provider_allowlist(
        routes.clone(),
        Some(&["llamacpp".to_string()]),
        "gpt-5.5",
        "OpenAI",
        Some("openai-oauth"),
    );
    let models: Vec<&str> = filtered.iter().map(|r| r.model.as_str()).collect();
    assert_eq!(models, ["gpt-5.5", "qwen3-coder"]);

    // A filter matching nothing falls back to the full list.
    let filtered = filter_routes_by_provider_allowlist(
        routes.clone(),
        Some(&["nonexistent".to_string()]),
        "unrelated-current",
        "OpenAI",
        None,
    );
    assert_eq!(filtered.len(), routes.len());

    // None / empty / blank-entry allowlists are no-ops.
    assert_eq!(
        filter_routes_by_provider_allowlist(routes.clone(), None, "x", "OpenAI", None).len(),
        2
    );
    assert_eq!(
        filter_routes_by_provider_allowlist(routes.clone(), Some(&[]), "x", "OpenAI", None,).len(),
        2
    );
    assert_eq!(
        filter_routes_by_provider_allowlist(
            routes,
            Some(&["  ".to_string()]),
            "x",
            "OpenAI",
            None,
        )
        .len(),
        2
    );
}

#[test]
fn provider_allowlist_does_not_keep_disallowed_route_sharing_current_model() {
    let routes = vec![
        model_route(
            "moonshotai/Kimi-K3",
            "my-provider",
            "openai-compatible:my-provider",
        ),
        model_route("moonshotai/Kimi-K3", "Copilot", "copilot"),
    ];

    let filtered = filter_routes_by_provider_allowlist(
        routes,
        Some(&["my-provider".to_string()]),
        "moonshotai/Kimi-K3",
        "my-provider",
        Some("openai-compatible:my-provider"),
    );

    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].provider, "my-provider");
}

#[test]
fn provider_allowlist_keeps_only_exact_active_route_when_model_and_provider_overlap() {
    let routes = vec![
        model_route("gpt-5.5", "OpenAI", "openai-oauth"),
        model_route("gpt-5.5", "OpenAI", "openai-api-key"),
        model_route("gpt-5.5", "Copilot", "copilot"),
        model_route("qwen3-coder", "llama.cpp", "openai-compatible:llamacpp"),
    ];

    let filtered = filter_routes_by_provider_allowlist(
        routes,
        Some(&["llamacpp".to_string()]),
        "gpt-5.5",
        "OpenAI",
        Some("openai-oauth"),
    );

    let routes: Vec<(&str, &str, &str)> = filtered
        .iter()
        .map(|route| {
            (
                route.model.as_str(),
                route.provider.as_str(),
                route.api_method.as_str(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        [
            ("gpt-5.5", "OpenAI", "openai-oauth"),
            ("qwen3-coder", "llama.cpp", "openai-compatible:llamacpp"),
        ]
    );
}
