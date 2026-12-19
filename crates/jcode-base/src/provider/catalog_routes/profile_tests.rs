// Purpose: Exercise named profile filtering, remote cache provenance and OpenRouter alternatives.
// Invariants: Keep custom models on their configured profile and reject stale endpoint identities and non-chat defaults.
// Outbound module/file tree:
// crates/jcode-base/src/provider/catalog_routes/profile_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/catalog_routes/openrouter.rs
// ├── crates/jcode-base/src/provider/catalog_routes_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

/// Issue #694 through the real path a user hits: a custom
/// `[providers.<name>]` profile in config.toml. The picker must route the
/// model to that profile, and must not offer it a Copilot route.
#[test]
fn custom_config_profile_model_is_routed_and_not_offered_a_copilot_route() {
    let _guard = EnvGuard::new();
    let jcode_home = jcode_env::var_os("JCODE_HOME").expect("JCODE_HOME set");
    std::fs::write(
        std::path::PathBuf::from(jcode_home).join("config.toml"),
        "[providers.omlx]\ntype = \"openai-compatible\"\nbase_url = \"http://127.0.0.1:18000/v1\"\ndefault_model = \"KAT-Coder-V2.5-Dev-OptiQ-4bit\"\n",
    )
    .expect("write config.toml");
    crate::config::invalidate_config_cache();

    let model = "KAT-Coder-V2.5-Dev-OptiQ-4bit";
    let route = remote_openai_compatible_route_for_model(model)
        .expect("custom config profile model must be routed to its profile");
    assert_eq!(route.provider, "omlx");
    assert_eq!(route.api_method, "openai-compatible:omlx");
    assert!(
        !remote_model_should_offer_copilot_route(model),
        "a custom profile's model must never be offered a Copilot route"
    );

    // The full fallback builder (what the picker renders) agrees.
    let routes = remote_model_routes_fallback(Some("omlx"), &[model.to_string()]);
    assert!(
        routes
            .iter()
            .all(|route| !route.api_method.contains("copilot")),
        "picker routes must not contain a copilot route: {routes:?}"
    );
    assert!(
        routes
            .iter()
            .any(|route| route.api_method == "openai-compatible:omlx"),
        "picker routes must include the profile route: {routes:?}"
    );
}

/// Issue #694 across both route sources. The picker is fed either by the
/// server-built catalog (named profile routes) or, before that frame
/// arrives, by the client-side fallback. Neither may attach a Copilot
/// route to a custom profile model, otherwise the label flickers to
/// Copilot and the selected id becomes a copilot-prefixed id.
#[test]
fn custom_config_profile_model_never_gets_a_copilot_route_from_either_source() {
    let _guard = EnvGuard::new();
    let jcode_home = jcode_env::var_os("JCODE_HOME").expect("JCODE_HOME set");
    std::fs::write(
        std::path::PathBuf::from(jcode_home).join("config.toml"),
        "[providers.omlx]\ntype = \"openai-compatible\"\nbase_url = \"http://127.0.0.1:18000/v1\"\ndefault_model = \"KAT-Coder-V2.5-Dev-OptiQ-4bit\"\n",
    )
    .expect("write config.toml");
    crate::config::invalidate_config_cache();

    let model = "KAT-Coder-V2.5-Dev-OptiQ-4bit";

    // Source 1: the named-profile routes the server contributes.
    let named = named_provider_profile_routes(
        "omlx",
        crate::config::config()
            .providers
            .get("omlx")
            .expect("omlx profile"),
    );
    assert!(
        named
            .iter()
            .any(|route| route.model == model && route.api_method == "openai-compatible:omlx"),
        "server catalog must offer the profile route: {named:?}"
    );

    // Source 2: the client-side fallback, including the lightweight
    // variant used while route details are still refreshing.
    for routes in [
        remote_model_routes_fallback(Some("omlx"), &[model.to_string()]),
        remote_model_routes_lightweight_fallback(Some("omlx"), &[model.to_string()], model),
    ] {
        assert!(!routes.is_empty(), "fallback must offer the model");
        assert!(
            routes.iter().all(|route| {
                !route.api_method.contains("copilot") && route.provider != "Copilot"
            }),
            "no source may attach a Copilot route: {routes:?}"
        );
    }
}

#[test]
fn named_profile_merge_skips_builtin_duplicate_and_keeps_config_only_models() {
    let built_in = ModelRoute {
        catalog_metadata: None,
        model: "Acme-Coder-Large".into(),
        provider: "Acme".into(),
        api_method: "openai-compatible:acme".into(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    };
    let configured_duplicate = ModelRoute {
        provider: "acme".into(),
        model: "acme-coder-large".into(),
        ..built_in.clone()
    };
    let config_only = ModelRoute {
        provider: "acme".into(),
        model: "Acme-Coder-Small".into(),
        ..built_in.clone()
    };

    let merged = without_existing_model_routes(
        std::slice::from_ref(&built_in),
        vec![configured_duplicate, config_only.clone()],
    );

    assert_eq!(merged, vec![config_only]);
}

#[test]
fn named_profile_routes_exclude_generation_only_and_preserve_model_metadata() {
    let profile = crate::config::NamedProviderConfig {
        base_url: "https://api.example.test/v1".into(),
        default_model: Some("chat-vision".into()),
        models: vec![
            crate::config::NamedProviderModelConfig {
                id: "chat-vision".into(),
                context_window: Some(1_000_000),
                max_input_tokens: Some(900_000),
                max_output_tokens: Some(32_000),
                reasoning: Some(true),
                supports_thinking: Some(true),
                reasoning_efforts: vec!["max".into(), "low".into(), "high".into()],
                input: vec!["text".into(), "image".into()],
                output: vec!["text".into()],
                supported_endpoints: vec!["chat/completions".into(), "responses".into()],
                supports_tool_calls: Some(true),
                supports_streaming: Some(true),
                supports_structured_outputs: Some(true),
                supports_chat: Some(true),
                ..Default::default()
            },
            crate::config::NamedProviderModelConfig {
                id: "video-only".into(),
                input: vec!["text".into()],
                output: vec!["video".into()],
                supported_endpoints: vec!["videos".into()],
                supports_chat: Some(false),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let routes = named_provider_profile_routes("example", &profile);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].model, "chat-vision");
    let metadata = routes[0].catalog_metadata.as_ref().unwrap();
    assert_eq!(metadata.context_window, Some(1_000_000));
    assert_eq!(metadata.max_input_tokens, Some(900_000));
    assert_eq!(metadata.max_output_tokens, Some(32_000));
    assert_eq!(metadata.input_modalities, ["text", "image"]);
    assert_eq!(metadata.output_modalities, ["text"]);
    assert_eq!(
        metadata.supported_endpoints,
        ["chat/completions", "responses"]
    );
    assert_eq!(metadata.supports_image_input, Some(true));
    assert_eq!(metadata.supports_tool_calls, Some(true));
    assert_eq!(metadata.supports_streaming, Some(true));
    assert_eq!(metadata.supports_structured_outputs, Some(true));
    assert_eq!(metadata.supports_thinking, Some(true));
    assert_eq!(metadata.reasoning_efforts, ["max", "low", "high"]);

    let remote_route = named_provider_profile_route_for_model_in(
        "chat-vision",
        &std::collections::BTreeMap::from([("example".into(), profile)]),
    )
    .expect("configured model must resolve remotely");
    assert_eq!(remote_route, routes[0]);
}

#[test]
fn named_profile_blocks_generation_only_default_from_picker_fallback() {
    let profile = crate::config::NamedProviderConfig {
        base_url: "https://api.example.test/v1".into(),
        default_model: Some("video-only".into()),
        models: vec![crate::config::NamedProviderModelConfig {
            id: "video-only".into(),
            output: vec!["video".into()],
            supports_chat: Some(false),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(named_provider_profile_routes("example", &profile).is_empty());
}

#[test]
fn remote_compatible_route_uses_live_cache_and_does_not_mark_fallback() {
    let guard = EnvGuard::new();
    guard.save_opencode_cache("https://opencode.ai/zen/v1", &["qwen3.6-plus"]);

    let route = remote_openai_compatible_route_for_model("qwen3.6-plus")
        .expect("live-cache-only OpenCode model should be routed");

    assert_eq!(route.provider, "OpenCode Zen");
    assert_eq!(route.api_method, "openai-compatible:opencode");
    assert_eq!(route.detail, "https://opencode.ai/zen/v1");
    assert!(!route.detail.contains("fallback"));
}

#[test]
fn slash_model_fallback_prefers_matching_compatible_profile() {
    let guard = EnvGuard::new();
    let model = "vendouple/gpt-5.6-sol";
    guard.save_opencode_cache("https://opencode.ai/zen/v1", &[model]);

    let routes = remote_model_routes_fallback(Some("OpenCode Zen"), &[model.to_string()]);

    assert_eq!(routes.len(), 1, "unexpected fallback routes: {routes:?}");
    assert_eq!(routes[0].provider, "OpenCode Zen");
    assert_eq!(routes[0].api_method, "openai-compatible:opencode");
    assert!(routes[0].available);
}

#[test]
fn current_compatible_profile_accepts_only_cataloged_slash_models() {
    let guard = EnvGuard::new();
    let model = "vendouple/gpt-5.6-sol";
    guard.save_opencode_cache("https://opencode.ai/zen/v1", &[model]);

    let route = remote_current_openai_compatible_route_for_model(Some("OpenCode Zen"), model)
        .expect("cataloged slash model should use the current compatible profile");
    assert_eq!(route.api_method, "openai-compatible:opencode");
    assert!(
        remote_current_openai_compatible_route_for_model(Some("OpenCode Zen"), "unknown/model")
            .is_none()
    );
}

#[test]
fn remote_compatible_route_marks_static_model_list_fallback() {
    let _guard = EnvGuard::new();

    let route = remote_openai_compatible_route_for_model("glm-4.7")
        .expect("static OpenCode fallback model should be routed");

    assert_eq!(route.provider, "OpenCode Zen");
    assert!(
        route
            .detail
            .contains("fallback: static provider model list")
    );
}

#[test]
fn remote_compatible_route_ignores_live_cache_from_wrong_api_base() {
    let guard = EnvGuard::new();
    guard.save_opencode_cache("https://wrong.example.test/v1", &["qwen3.6-plus"]);

    assert!(remote_openai_compatible_route_for_model("qwen3.6-plus").is_none());
}

fn save_openrouter_catalog_cache(model_ids: &[&str]) {
    let jcode_home = jcode_env::var_os("JCODE_HOME").expect("JCODE_HOME set");
    let cache_dir = std::path::PathBuf::from(jcode_home).join("cache");
    std::fs::create_dir_all(&cache_dir).expect("create cache dir");
    let cache = jcode_provider_openrouter::DiskCache {
        cached_at: jcode_provider_openrouter::current_unix_secs().expect("current unix time"),
        source_api_base: None,
        models: model_ids
            .iter()
            .map(|id| jcode_provider_openrouter::ModelInfo {
                id: (*id).to_string(),
                name: String::new(),
                context_length: None,
                pricing: jcode_provider_openrouter::ModelPricing::default(),
                created: None,
                ..Default::default()
            })
            .collect(),
    };
    std::fs::write(
        cache_dir.join("openrouter_models.json"),
        serde_json::to_string(&cache).expect("serialize cache"),
    )
    .expect("write cache");
}

/// OpenRouter alternative routes must not be fabricated for models the
/// OpenRouter catalog definitively does not list (e.g. the
/// ChatGPT-exclusive `gpt-5.3-codex-spark`), while staying optimistic
/// when no catalog cache exists yet.
#[test]
fn openrouter_alternative_routes_skip_models_absent_from_catalog() {
    let _guard = EnvGuard::new();

    // No catalog cache: optimistic, spark gets a fallback route.
    let mut routes = Vec::new();
    let mut stats = OpenRouterRouteStats::default();
    append_openrouter_alternative_routes(&mut routes, &mut stats);
    assert!(
        routes
            .iter()
            .any(|r| r.model == "gpt-5.3-codex-spark" && r.api_method == "openrouter"),
        "without a catalog cache the fallback route stays optimistic"
    );

    // Fresh catalog listing codex but not spark: spark route is dropped.
    save_openrouter_catalog_cache(&["openai/gpt-5.3-codex", "openai/gpt-5.5"]);
    let mut routes = Vec::new();
    let mut stats = OpenRouterRouteStats::default();
    append_openrouter_alternative_routes(&mut routes, &mut stats);
    assert!(
        !routes
            .iter()
            .any(|r| r.model == "gpt-5.3-codex-spark" && r.api_method == "openrouter"),
        "catalog-confirmed-absent model must not get an OpenRouter fallback route"
    );
    assert!(
        routes
            .iter()
            .any(|r| r.model == "gpt-5.3-codex" && r.api_method == "openrouter"),
        "catalog-listed model keeps its OpenRouter fallback route"
    );
}
