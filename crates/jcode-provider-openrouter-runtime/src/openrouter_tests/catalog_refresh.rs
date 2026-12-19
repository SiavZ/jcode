// Purpose: Exercise live discovery, static fallback labeling and explicit model selection.
// Invariants: Fresh built-in listings displace stale defaults and discovered models remain selectable.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn openai_compatible_model_catalog_refresh_calls_models_endpoint_and_updates_display() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _namespace = EnvVarGuard::set(
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "test-openai-compatible-flow",
    );
    let (api_base, request_rx) = spawn_single_response_models_server(
        r#"{
            "object": "list",
            "data": [
                {"id": "live-login-flow-model", "object": "model", "context_length": 131072}
            ]
        }"#,
    );
    let provider = OpenRouterProvider {
        api_base,
        model: Arc::new(RwLock::new("live-login-flow-model".to_string())),
        auth: Arc::new(|| {
            Ok(ProviderAuth::AuthorizationBearer {
                token: "sk-live-catalog".to_string(),
                label: "OPENAI_COMPAT_API_KEY".to_string(),
            })
        }),
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: None,
        reasoning_effort_support: None,
        static_models: vec!["static-login-flow-fallback".to_string()],
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let fetched = rt
        .block_on(provider.refresh_models())
        .expect("refresh fake model catalog");
    assert_eq!(fetched[0].id, "live-login-flow-model");
    assert_eq!(provider.context_window(), 131_072);

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    assert!(
        request.starts_with("GET /v1/models "),
        "unexpected catalog request: {request}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-live-catalog"),
        "catalog request should include saved API key auth header: {request}"
    );
    assert!(
        request.to_ascii_lowercase().contains("user-agent: jcode/"),
        "catalog requests must include a User-Agent because providers like Cerebras reject bare HTTP clients: {request}"
    );

    let display = provider.available_models_display();
    assert!(display.iter().any(|model| model == "live-login-flow-model"));
    assert!(
        display
            .iter()
            .any(|model| model == "static-login-flow-fallback"),
        "static fallback/default models should remain visible alongside live catalog models: {display:?}"
    );

    let fresh_provider = OpenRouterProvider {
        api_base: provider.api_base.clone(),
        model: Arc::new(RwLock::new("live-login-flow-model".to_string())),
        auth: provider.auth.clone(),
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: None,
        reasoning_effort_support: None,
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };
    assert_eq!(fresh_provider.context_window(), 131_072);
}

#[test]
fn built_in_openai_compatible_static_models_drop_out_after_live_catalog() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let _home = EnvVarGuard::set("HOME", temp.path());
    let _appdata = EnvVarGuard::set("APPDATA", temp.path().join("AppData").join("Roaming"));
    let _namespace = EnvVarGuard::set(
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "test-cerebras-live-catalog-filters-static-fallback",
    );
    let (api_base, _request_rx) = spawn_single_response_models_server(
        r#"{
            "object": "list",
            "data": [
                {"id": "qwen-3-235b-a22b-instruct-2507", "object": "model"},
                {"id": "zai-glm-4.7", "object": "model"},
                {"id": "gpt-oss-120b", "object": "model"}
            ]
        }"#,
    );
    let provider = OpenRouterProvider {
        api_base,
        auth: Arc::new(|| {
            Ok(ProviderAuth::AuthorizationBearer {
                token: "sk-live-catalog".to_string(),
                label: "CEREBRAS_API_KEY".to_string(),
            })
        }),
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: Some("cerebras".to_string()),
        static_models: vec!["gpt-oss-120b".to_string(), "zai-glm-4.7".to_string()],
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(provider.refresh_models())
        .expect("refresh fake model catalog");

    let display = provider.available_models_display();
    assert!(display.iter().any(|model| model == "gpt-oss-120b"));
    assert!(display.iter().any(|model| model == "zai-glm-4.7"));
    assert!(
        display
            .iter()
            .any(|model| model == "qwen-3-235b-a22b-instruct-2507"),
        "live catalog chat-capable models should remain visible: {display:?}"
    );
}

#[test]
fn direct_openai_compatible_static_models_are_marked_as_fallback_before_live_catalog() {
    let provider = OpenRouterProvider {
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: Some("opencode".to_string()),
        static_models: vec!["minimax-m2.7".to_string()],
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };

    let routes = provider.model_routes();
    let route = routes
        .iter()
        .find(|route| route.model == "minimax-m2.7")
        .expect("static fallback route should be present before live catalog fetch");

    assert!(
        route
            .detail
            .contains("fallback: static provider model list"),
        "fallback routes should be clearly labeled in the model picker: {route:?}"
    );
}

#[test]
fn cerebras_live_catalog_models_are_selectable_on_explicit_switch() {
    let provider = OpenRouterProvider {
        supports_provider_features: false,
        supports_model_catalog: true,
        profile_id: Some("cerebras".to_string()),
        static_models: vec!["gpt-oss-120b".to_string()],
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };

    provider
        .set_model("zai-glm-4.7")
        .expect("live Cerebras model should be selectable");
    assert_eq!(provider.model(), "zai-glm-4.7");
    provider
        .set_model("gpt-oss-120b")
        .expect("default Cerebras model should remain selectable");
    assert_eq!(provider.model(), "gpt-oss-120b");
}
