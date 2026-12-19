// Purpose: Check switching, profile priority, legacy availability, regional cache isolation and model capabilities.
// Invariants: Hide duplicate foundation entries without losing the explicit profile and keep unusable routes disabled.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/tests/routes.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn switches_arbitrary_model_ids() {
    let _guard = lock_test_env();
    let p = BedrockProvider::new();
    p.set_model("us.anthropic.claude-3-5-sonnet-20241022-v2:0")
        .unwrap();
    assert_eq!(p.model(), "us.anthropic.claude-3-5-sonnet-20241022-v2:0");
}

#[test]
fn maps_profile_required_foundation_model_to_inference_profile() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    p.profile_required_models
        .write()
        .unwrap()
        .insert("amazon.nova-2-lite-v1:0".to_string());
    p.inference_profile_routes.write().unwrap().insert(
        "amazon.nova-2-lite-v1:0".to_string(),
        "us.amazon.nova-2-lite-v1:0".to_string(),
    );

    p.set_model("amazon.nova-2-lite-v1:0").unwrap();

    assert_eq!(p.model(), "us.amazon.nova-2-lite-v1:0");
}

#[test]
fn maps_foundation_model_from_stale_cached_profile_list() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    *p.fetched_inference_profiles.write().unwrap() = vec![
        "global.amazon.nova-2-lite-v1:0".to_string(),
        "us.amazon.nova-2-lite-v1:0".to_string(),
    ];

    p.set_model("amazon.nova-2-lite-v1:0").unwrap();

    assert_eq!(p.model(), "us.amazon.nova-2-lite-v1:0");
}

#[test]
fn hides_profile_required_foundation_model_when_profile_route_exists() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    *p.fetched_models.write().unwrap() = vec!["amazon.nova-2-lite-v1:0".to_string()];
    *p.fetched_inference_profiles.write().unwrap() = vec!["us.amazon.nova-2-lite-v1:0".to_string()];
    p.profile_required_models
        .write()
        .unwrap()
        .insert("amazon.nova-2-lite-v1:0".to_string());
    p.inference_profile_routes.write().unwrap().insert(
        "amazon.nova-2-lite-v1:0".to_string(),
        "us.amazon.nova-2-lite-v1:0".to_string(),
    );

    let display = p.all_display_models();

    assert!(
        !display
            .iter()
            .any(|model| model == "amazon.nova-2-lite-v1:0")
    );
    assert!(
        display
            .iter()
            .any(|model| model == "us.amazon.nova-2-lite-v1:0")
    );
}

#[test]
fn hides_foundation_model_when_profile_route_exists() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    *p.fetched_models.write().unwrap() = vec!["amazon.nova-2-lite-v1:0".to_string()];
    *p.fetched_inference_profiles.write().unwrap() = vec!["us.amazon.nova-2-lite-v1:0".to_string()];
    p.inference_profile_routes.write().unwrap().insert(
        "amazon.nova-2-lite-v1:0".to_string(),
        "us.amazon.nova-2-lite-v1:0".to_string(),
    );

    let display = p.all_display_models();

    assert!(
        !display
            .iter()
            .any(|model| model == "amazon.nova-2-lite-v1:0")
    );
    assert!(
        display
            .iter()
            .any(|model| model == "us.amazon.nova-2-lite-v1:0")
    );
}

#[test]
fn profile_required_foundation_model_without_profile_route_is_disabled() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    *p.fetched_models.write().unwrap() = vec!["amazon.nova-2-lite-v1:0".to_string()];
    p.profile_required_models
        .write()
        .unwrap()
        .insert("amazon.nova-2-lite-v1:0".to_string());

    let route = p
        .model_routes()
        .into_iter()
        .find(|route| route.model == "amazon.nova-2-lite-v1:0")
        .expect("profile-required foundation model should be listed with a reason");

    assert!(!route.available);
    assert!(route.detail.contains("requires an inference profile"));
}

#[test]
fn global_inference_profiles_use_foundation_capabilities_and_detail() {
    let _guard = lock_test_env();
    let p = BedrockProvider::new();
    *p.fetched_inference_profiles.write().unwrap() =
        vec!["global.amazon.nova-2-lite-v1:0".to_string()];

    let route = p
        .model_routes()
        .into_iter()
        .find(|route| route.model == "global.amazon.nova-2-lite-v1:0")
        .expect("global inference profile should be listed");

    assert!(route.available);
    assert!(
        route
            .detail
            .contains("inference profile for amazon.nova-2-lite-v1:0")
    );
    assert!(route.detail.contains("tools"));
    assert!(!route.detail.contains("no tools"));
}

#[test]
fn ignores_persisted_bedrock_catalog_from_different_region() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    {
        let _region = EnvVarGuard::set(REGION_ENV, "us-east-1");
        BedrockProvider::persist_catalog(
            &["openai.gpt-oss-120b-1:0".to_string()],
            &[],
            &HashSet::new(),
            &HashMap::new(),
            &HashSet::new(),
        );
    }
    let _region = EnvVarGuard::set(REGION_ENV, "us-east-2");

    let p = BedrockProvider::new();

    assert!(p.fetched_models.read().unwrap().is_empty());
}

#[test]
fn prefers_region_inference_profile_over_global_profile() {
    let _guard = lock_test_env();
    let _region = EnvVarGuard::set(REGION_ENV, "us-east-2");
    let mut routes = HashMap::new();

    BedrockProvider::insert_preferred_profile_route(
        &mut routes,
        "amazon.nova-2-lite-v1:0",
        "global.amazon.nova-2-lite-v1:0",
    );
    BedrockProvider::insert_preferred_profile_route(
        &mut routes,
        "amazon.nova-2-lite-v1:0",
        "us.amazon.nova-2-lite-v1:0",
    );

    assert_eq!(
        routes.get("amazon.nova-2-lite-v1:0").map(String::as_str),
        Some("us.amazon.nova-2-lite-v1:0")
    );
}

#[test]
fn known_context_and_vision_capabilities() {
    let _guard = lock_test_env();
    let p = BedrockProvider::new();
    p.set_model("anthropic.claude-3-5-sonnet-20241022-v2:0")
        .unwrap();
    assert!(p.supports_image_input());
    assert_eq!(p.context_window(), 200_000);
    p.set_model("amazon.nova-micro-v1:0").unwrap();
    assert!(!p.supports_image_input());
    assert_eq!(p.context_window(), 128_000);
}

#[test]
fn known_no_tool_models_do_not_advertise_tools() {
    assert!(!BedrockProvider::model_info("us.deepseek.r1-v1:0").supports_tools);
    assert!(!BedrockProvider::model_info("deepseek.v3.2").supports_tools);
    assert!(!BedrockProvider::model_info("mistral.mistral-large-3-675b-instruct").supports_tools);
    assert!(!BedrockProvider::model_info("openai.gpt-oss-120b-1:0").supports_tools);
    assert!(BedrockProvider::model_info("us.amazon.nova-2-lite-v1:0").supports_tools);
    assert!(BedrockProvider::model_info("us.anthropic.claude-sonnet-4-6").supports_tools);
}

#[test]
fn legacy_model_route_is_unavailable_with_reason() {
    let _guard = lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path().as_os_str());
    let _xdg = EnvVarGuard::set("XDG_CONFIG_HOME", temp.path().as_os_str());
    let p = BedrockProvider::new();
    *p.fetched_models.write().unwrap() = vec!["anthropic.claude-3-haiku-20240307-v1:0".to_string()];
    p.legacy_models
        .write()
        .unwrap()
        .insert("anthropic.claude-3-haiku-20240307-v1:0".to_string());

    let route = p
        .model_routes()
        .into_iter()
        .find(|route| route.model == "anthropic.claude-3-haiku-20240307-v1:0")
        .expect("legacy route should be listed");

    assert!(!route.available);
    assert!(route.detail.contains("legacy"));
}
