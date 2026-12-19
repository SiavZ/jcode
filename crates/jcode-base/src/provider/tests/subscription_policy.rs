// Purpose: Check Copilot name normalization, subscription admission, display filtering and remote fallback identity.
// Invariants: Only active managed mode enables curated catalog restrictions. Saved credentials alone must leave ordinary selection available.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/subscription_policy.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn test_normalize_copilot_model_name_claude() {
    assert_eq!(
        normalize_copilot_model_name("claude-opus-4.6"),
        Some("claude-opus-4-6")
    );
    assert_eq!(
        normalize_copilot_model_name("claude-sonnet-4.6"),
        Some("claude-sonnet-4-6")
    );
    assert_eq!(
        normalize_copilot_model_name("claude-sonnet-4.5"),
        Some("claude-sonnet-4-5")
    );
    assert_eq!(
        normalize_copilot_model_name("claude-haiku-4.5"),
        Some("claude-haiku-4-5")
    );
}

#[test]
fn test_normalize_copilot_model_name_already_canonical() {
    assert_eq!(normalize_copilot_model_name("claude-opus-4-6"), None);
    assert_eq!(normalize_copilot_model_name("claude-sonnet-4-6"), None);
    assert_eq!(normalize_copilot_model_name("gpt-5.3-codex"), None);
}

#[test]
fn test_normalize_copilot_model_name_unknown() {
    assert_eq!(normalize_copilot_model_name("gemini-3-pro-preview"), None);
    assert_eq!(normalize_copilot_model_name("grok-code-fast-1"), None);
}

#[test]
fn test_provider_for_model_copilot_dot_notation() {
    assert_eq!(provider_for_model("claude-opus-4.6"), Some("claude"));
    assert_eq!(provider_for_model("claude-sonnet-4.6"), Some("claude"));
    assert_eq!(provider_for_model("claude-haiku-4.5"), Some("claude"));
    assert_eq!(provider_for_model("gpt-4.1"), Some("openai"));
}

#[test]
fn test_subscription_model_guard_allows_only_curated_models_when_enabled() {
    let _guard = crate::storage::lock_test_env();
    crate::subscription_catalog::clear_runtime_env();
    crate::subscription_catalog::apply_runtime_env();

    assert!(ensure_model_allowed_for_subscription("claude-opus-5-5").is_ok());
    assert!(ensure_model_allowed_for_subscription("opus 5.5").is_ok());
    assert!(ensure_model_allowed_for_subscription("claude-sonnet-5-5").is_ok());
    assert!(ensure_model_allowed_for_subscription("sonnet 5.5").is_ok());
    assert!(ensure_model_allowed_for_subscription("gpt-6.1-sol").is_ok());
    assert!(ensure_model_allowed_for_subscription("claude-haiku-5-5").is_ok());
    assert!(ensure_model_allowed_for_subscription("claude-sonnet-4-6").is_ok());
    assert!(ensure_model_allowed_for_subscription("sonnet 4.6").is_ok());
    for model in [
        "claude-opus-4-8",
        "opus 4.8",
        "claude-opus-5",
        "claude-fable-5",
        "gpt-5.4",
        "gpt-5.5",
        "gpt-5.6-sol",
        "gpt-6-sol",
        "gpt-6-astra",
        "gpt-6-luna",
        "gpt-6.1-sol-pro",
        "qwen3-coder-next",
        "devstral-2-123b",
        "deepseek-v3.2",
        "nova-2-lite",
        "minimax-m2.5",
        "mistral-large-3",
        "kimi-k2.5",
        "kimi-k2-thinking",
        "nemotron-nano-3-30b",
        "gpt-oss-120b",
        "gpt-oss-20b",
        "qwen3-next-80b",
        "glm-5",
        "glm-4.7-flash",
    ] {
        assert!(
            ensure_model_allowed_for_subscription(model).is_err(),
            "{model}"
        );
    }

    crate::subscription_catalog::clear_runtime_env();
}

#[test]
fn test_hosted_model_guard_does_not_gate_models_by_legacy_tier() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::tempdir().expect("temp home");
    crate::env::set_var("JCODE_HOME", temp_home.path().to_string_lossy().to_string());
    crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV);
    crate::subscription_catalog::clear_runtime_env();
    crate::subscription_catalog::apply_runtime_env();

    // Every curated model is available to metered accounts. The router owns
    // spending-limit and model-policy enforcement.
    assert!(ensure_model_allowed_for_subscription("gpt-6.1-sol").is_ok());
    assert!(ensure_model_allowed_for_subscription("claude-haiku-5-5").is_ok());

    // Legacy cached tier metadata cannot change client-side availability.
    crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, "ultra");
    assert!(ensure_model_allowed_for_subscription("claude-haiku-5-5").is_ok());
    assert!(ensure_model_allowed_for_subscription("sol").is_ok());

    crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV);
    crate::env::remove_var("JCODE_HOME");
    crate::subscription_catalog::clear_runtime_env();
}

#[test]
fn test_filtered_display_models_respects_curated_subscription_catalog() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::tempdir().expect("temp home");
    crate::env::set_var("JCODE_HOME", temp_home.path().to_string_lossy().to_string());
    crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV);
    crate::subscription_catalog::clear_runtime_env();
    crate::subscription_catalog::apply_runtime_env();

    let filtered = filtered_display_models(vec![
        "claude-opus-4-8".to_string(),
        "claude-fable-5".to_string(),
        "gpt-5.5".to_string(),
        "gpt-5.6-sol".to_string(),
        "gpt-6-sol".to_string(),
        "gpt-6-astra".to_string(),
        "gpt-6-luna".to_string(),
        "gpt-6.1-sol-pro".to_string(),
        "minimax-m2.5".to_string(),
        "gpt-5.4".to_string(),
        "claude-opus-5-5".to_string(),
        "claude-sonnet-5-5".to_string(),
        "gpt-6.1-sol".to_string(),
        "claude-haiku-5-5".to_string(),
    ]);

    // Every curated hosted model is shown, while unknown router models remain hidden.
    assert_eq!(
        filtered,
        vec![
            "claude-opus-5-5".to_string(),
            "claude-sonnet-5-5".to_string(),
            "gpt-6.1-sol".to_string(),
            "claude-haiku-5-5".to_string(),
        ]
    );

    crate::env::set_var(crate::subscription_catalog::JCODE_TIER_ENV, "ultra");
    let filtered = filtered_display_models(vec![
        "claude-haiku-5-5".to_string(),
        "gpt-6.1-sol".to_string(),
        "gpt-5.4".to_string(),
    ]);
    assert_eq!(
        filtered,
        vec!["claude-haiku-5-5".to_string(), "gpt-6.1-sol".to_string()]
    );

    crate::env::remove_var(crate::subscription_catalog::JCODE_TIER_ENV);
    crate::env::remove_var("JCODE_HOME");
    crate::subscription_catalog::clear_runtime_env();
}

#[test]
fn test_remote_jcode_subscription_fallback_keeps_managed_route_identity() {
    let models = vec![
        "claude-opus-5-5".to_string(),
        "claude-sonnet-5-5".to_string(),
        "claude-haiku-5-5".to_string(),
        "gpt-6.1-sol".to_string(),
    ];
    let routes = remote_model_routes_fallback(
        Some(crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME),
        &models,
    );

    assert_eq!(
        routes
            .iter()
            .map(|route| route.model.as_str())
            .collect::<Vec<_>>(),
        vec![
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "gpt-6.1-sol",
        ]
    );
    assert!(routes.iter().all(|route| {
        route.provider == crate::subscription_catalog::JCODE_PROVIDER_DISPLAY_NAME
            && route.api_method == crate::subscription_catalog::JCODE_ROUTE_API_METHOD
            && route.available
    }));
}

#[test]
fn test_subscription_filters_do_not_activate_from_saved_credentials_alone() {
    let _guard = crate::storage::lock_test_env();
    crate::subscription_catalog::clear_runtime_env();
    crate::env::set_var(crate::subscription_catalog::JCODE_API_KEY_ENV, "test-key");

    assert!(ensure_model_allowed_for_subscription("gpt-5.4").is_ok());
    assert_eq!(
        filtered_display_models(vec!["gpt-5.4".to_string(), "claude-opus-4-8".to_string(),]),
        vec!["gpt-5.4".to_string(), "claude-opus-4-8".to_string()]
    );

    crate::env::remove_var(crate::subscription_catalog::JCODE_API_KEY_ENV);
    crate::subscription_catalog::clear_runtime_env();
}
