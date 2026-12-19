// Purpose: Challenge picker matching, catalog provenance and visible transcript validation.
// Invariants: Reject fallback or unlisted routes and duplicate or out-of-order success markers.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/lifecycle_driver/tests/rejection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests.rs
// └── crates/jcode-provider-doctor/src/lifecycle_driver_result_assertions.rs
use super::*;

#[test]
fn picker_switch_target_uses_profile_route_not_matching_label_only_route() {
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    let auth = AuthChanged {
        credential_source: Some(spec.auth_path.credential_source()),
        auth_method: Some(spec.auth_path.auth_method()),
        expected_runtime: Some(RuntimeProviderKey::new("openai-compatible")),
        expected_catalog_namespace: Some(CatalogNamespace::new(spec.provider_id)),
        ..AuthChanged::new(spec.provider_id)
    };
    let activation = activate_auth_change(&AuthActivationRequest::new(None, Some(auth)));
    let routes = vec![
        ModelRoute {
            catalog_metadata: None,
            model: "wrong-profile-first".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible:other-provider".to_string(),
            available: true,
            detail: "wrong namespace".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "qwen-3-235b-a22b-instruct-2507".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible:cerebras".to_string(),
            available: true,
            detail: "correct namespace".to_string(),
            usage: None,
            cheapness: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "llama3.1-8b".to_string(),
            provider: "Cerebras".to_string(),
            api_method: "openai-compatible:cerebras".to_string(),
            available: true,
            detail: "correct namespace".to_string(),
            usage: None,
            cheapness: None,
        },
    ];

    let picker = PickerSnapshot::build(
        &spec,
        &activation,
        Some("qwen-3-235b-a22b-instruct-2507"),
        &routes,
    );

    assert_eq!(
        picker.provider_entries,
        vec![
            "qwen-3-235b-a22b-instruct-2507".to_string(),
            "llama3.1-8b".to_string()
        ]
    );
    assert_eq!(picker.switch_target.as_deref(), Some("llama3.1-8b"));
    assert_eq!(
        picker.switch_route_api_method.as_deref(),
        Some("openai-compatible:cerebras")
    );
    assert!(
        !picker
            .provider_entries
            .iter()
            .any(|model| model == "wrong-profile-first")
    );
}

#[test]
fn auth_lifecycle_success_rejects_static_fallback_route_sources() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    let mut result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");
    for route in &mut result.catalog_routes {
        route.detail = "fixture static fallback route".to_string();
    }

    assert!(
        result.catalog_report.ok(),
        "the catalog shape is valid, so only source attribution should fail"
    );
    let panic = std::panic::catch_unwind(|| result.assert_success(&spec))
        .expect_err("static fallback routes must not satisfy happy auth lifecycle");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    assert!(
        message.contains("static fallback"),
        "unexpected assertion failure: {message}"
    );
}

#[test]
fn auth_lifecycle_success_rejects_provider_routes_not_returned_by_live_catalog() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    let mut result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");
    result.catalog_routes.push(ModelRoute {
        catalog_metadata: None,
        model: "zai-glm-4.7".to_string(),
        provider: "Cerebras".to_string(),
        api_method: "openai-compatible:cerebras".to_string(),
        available: true,
        detail: "https://api.cerebras.ai/v1".to_string(),
        usage: None,
        cheapness: None,
    });
    result.catalog_report = validate_catalog_invariants(
        &result.activation,
        result.picker.selected_model.as_deref(),
        &result.catalog_routes,
    );
    result.picker = PickerSnapshot::build(
        &spec,
        &result.activation,
        result.picker.selected_model.as_deref(),
        &result.catalog_routes,
    );

    assert!(
        result.catalog_report.ok(),
        "the route shape is valid, so only live-catalog membership should fail"
    );
    assert!(
        result
            .picker
            .provider_entries
            .iter()
            .any(|model| model == "zai-glm-4.7"),
        "test setup should mimic a stale static/provider route leaking into /model"
    );
    assert_rejected_success(
        &spec,
        result,
        "provider route absent from live catalog",
        "not returned by the live catalog",
    );
}

#[test]
fn auth_lifecycle_success_rejects_duplicate_or_out_of_order_transcript_markers() {
    let driver = AuthLifecycleDriver::new().expect("driver");
    let spec = AuthLifecycleSpec::cerebras_fixture(AuthLifecycleAuthPath::RemoteTuiPasteApiKey);
    let result = driver
        .run_openai_compatible_fixture(&spec)
        .expect("lifecycle result");

    let mut duplicated = result.clone();
    duplicated
        .transcript
        .push("**Model ready:** `duplicate`\nDuplicate final success.".to_string());
    let duplicate_panic = std::panic::catch_unwind(|| duplicated.assert_success(&spec))
        .expect_err("duplicate final catalog update must not satisfy happy auth lifecycle");
    let duplicate_message = duplicate_panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| duplicate_panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    assert!(
        duplicate_message.contains("duplicate"),
        "unexpected assertion failure: {duplicate_message}"
    );

    let mut out_of_order = result.clone();
    out_of_order.transcript.swap(1, 2);
    let order_panic = std::panic::catch_unwind(|| out_of_order.assert_success(&spec))
        .expect_err("out-of-order auth transcript must not satisfy happy lifecycle");
    let order_message = order_panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| order_panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown panic");
    assert!(
        order_message.contains("out of order"),
        "unexpected assertion failure: {order_message}"
    );
}
