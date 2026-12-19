// Purpose: Check catalog warnings, duplicate names, stale providers and configured post-login model choices.
// Invariants: A model is valid only on a matching available route and a compatible configured default outranks a fallback.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle_tests/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/selection.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn post_auth_model_selection_reselects_duplicate_model_name_from_matching_provider_route() {
    let activation = AuthActivationResult {
        provider_id: Some("cerebras".to_string()),
        provider_label: Some("Cerebras".to_string()),
        activated_model: Some("llama3.1-8b".to_string()),
        expected_runtime: Some("openai-compatible".to_string()),
        expected_catalog_namespace: Some("cerebras".to_string()),
    };
    let routes = vec![
        route(
            "llama3.1-8b",
            "Other Gateway",
            "openai-compatible:other",
            true,
        ),
        route(
            "llama3.1-8b",
            "Cerebras",
            "openai-compatible:cerebras",
            true,
        ),
    ];

    assert_eq!(
        provider_model_to_select_after_auth(&activation, Some("llama3.1-8b"), &routes),
        Some("llama3.1-8b".to_string()),
        "duplicate model IDs must force an explicit provider-profile model switch"
    );
}

#[test]
fn catalog_invariants_pass_when_selected_model_matches_provider_route() {
    let activation = AuthActivationResult {
        provider_id: Some("cerebras".to_string()),
        provider_label: Some("Cerebras".to_string()),
        activated_model: Some("llama3.1-8b".to_string()),
        expected_runtime: Some("openai-compatible".to_string()),
        expected_catalog_namespace: Some("cerebras".to_string()),
    };
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai", true),
        route(
            "llama3.1-8b",
            "Cerebras",
            "openai-compatible:cerebras",
            true,
        ),
    ];

    let report = validate_catalog_invariants(&activation, Some("llama3.1-8b"), &routes);

    assert!(
        report.ok(),
        "unexpected warning: {:?}",
        report.warning_message()
    );
    assert_eq!(report.selectable_provider_routes, 1);
}

#[test]
fn catalog_invariants_reject_generic_openai_compatible_route_for_namespaced_auth() {
    let activation = AuthActivationResult {
        provider_id: Some("cerebras".to_string()),
        provider_label: Some("Cerebras".to_string()),
        activated_model: Some("llama3.1-8b".to_string()),
        expected_runtime: Some("openai-compatible".to_string()),
        expected_catalog_namespace: Some("cerebras".to_string()),
    };
    let routes = vec![route("llama3.1-8b", "Cerebras", "openai-compatible", true)];

    let report = validate_catalog_invariants(&activation, Some("llama3.1-8b"), &routes);

    assert!(
        !report.ok(),
        "generic openai-compatible route should not satisfy namespaced auth: {report:?}"
    );
    assert_eq!(report.selectable_provider_routes, 0);
    assert!(
        report
            .warning_message()
            .expect("warning")
            .contains("Expected selectable Cerebras model routes")
    );
}

#[test]
fn catalog_invariants_warn_when_selected_model_is_from_stale_provider() {
    let activation = AuthActivationResult {
        provider_id: Some("cerebras".to_string()),
        provider_label: Some("Cerebras".to_string()),
        activated_model: Some("llama3.1-8b".to_string()),
        expected_runtime: Some("openai-compatible".to_string()),
        expected_catalog_namespace: Some("cerebras".to_string()),
    };
    let routes = vec![route("gpt-5.5", "OpenAI", "openai", true)];

    let report = validate_catalog_invariants(&activation, Some("gpt-5.5"), &routes);

    assert!(!report.ok());
    let warning = report.warning_message().expect("warning expected");
    assert!(warning.contains("Expected selectable Cerebras model routes"));
    assert!(warning.contains("Selected model: `gpt-5.5`"));
}

#[test]
fn post_auth_model_selection_prefers_matching_provider_route_over_stale_model() {
    let activation = AuthActivationResult {
        provider_id: Some("cerebras".to_string()),
        provider_label: Some("Cerebras".to_string()),
        activated_model: Some("qwen-3-235b-a22b-instruct-2507".to_string()),
        expected_runtime: Some("openai-compatible".to_string()),
        expected_catalog_namespace: Some("cerebras".to_string()),
    };
    let routes = vec![
        route("gpt-5.5", "OpenAI", "openai", true),
        route(
            "qwen-3-235b-a22b-instruct-2507",
            "Cerebras",
            "openai-compatible:cerebras",
            true,
        ),
        route(
            "llama3.1-8b",
            "Cerebras",
            "openai-compatible:cerebras",
            true,
        ),
    ];

    assert_eq!(
        provider_model_to_select_after_auth(&activation, Some("gpt-5.5"), &routes).as_deref(),
        Some("qwen-3-235b-a22b-instruct-2507")
    );
    assert_eq!(
        provider_model_to_select_after_auth(
            &activation,
            Some("qwen-3-235b-a22b-instruct-2507"),
            &routes
        ),
        None
    );
}

#[test]
fn post_auth_model_selection_prefers_anthropic_flagship_over_catalog_order() {
    // Live Anthropic catalogs list `claude-haiku-4-5-...` before the
    // flagship, and an API-key login supplies no activated model. Plain
    // catalog order would auto-select Haiku; the flagship-first fallback
    // must land on the curated quality-first default (Opus 5) instead.
    let activation = AuthActivationResult {
        provider_id: Some("claude-api".to_string()),
        provider_label: Some("Anthropic".to_string()),
        activated_model: None,
        expected_runtime: None,
        expected_catalog_namespace: None,
    };
    let routes = vec![
        route("claude-haiku-4-5-20251001", "Anthropic", "claude-api", true),
        route("claude-opus-4-6", "Anthropic", "claude-api", true),
        route("claude-opus-4-8", "Anthropic", "claude-api", true),
        route("claude-opus-5", "Anthropic", "claude-api", true),
        route("claude-fable-5", "Anthropic", "claude-api", true),
        route("claude-sonnet-4-6", "Anthropic", "claude-api", true),
    ];

    assert_eq!(
        provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
        Some("claude-opus-5"),
        "API-key login should auto-select the Anthropic flagship, not the first catalog route"
    );
}

#[test]
fn post_auth_model_selection_preserves_configured_claude_model() {
    let activation = AuthActivationResult {
        provider_id: Some("claude-api".to_string()),
        provider_label: Some("Anthropic".to_string()),
        activated_model: None,
        expected_runtime: None,
        expected_catalog_namespace: None,
    };
    let routes = vec![
        route(
            jcode_provider_core::DEFAULT_CLAUDE_MODEL,
            "Anthropic",
            "claude-api",
            true,
        ),
        route("claude-opus-4-6", "Anthropic", "claude-api", true),
    ];

    assert_eq!(
        provider_model_to_select_after_auth_with_configured_default(
            &activation,
            Some("claude-opus-4-6"),
            Some(jcode_provider_core::DEFAULT_CLAUDE_MODEL),
            &routes,
        )
        .as_deref(),
        Some("claude-opus-4-6")
    );
}

#[test]
fn post_auth_model_selection_preserves_provider_prefixed_configured_default() {
    // Regression: config.provider.default_model is persisted by the model
    // picker as a full spec with an explicit provider prefix (e.g.
    // `claude-oauth:claude-sonnet-5`). Comparing that raw string against
    // route.model (always bare) must not silently miss and fall through
    // to the flagship-first pick (Opus) on every /login or
    // /refresh-model-list.
    let activation = AuthActivationResult {
        provider_id: Some("claude".to_string()),
        provider_label: Some("Anthropic".to_string()),
        activated_model: None,
        expected_runtime: None,
        expected_catalog_namespace: None,
    };
    let routes = vec![
        route(
            jcode_provider_core::DEFAULT_CLAUDE_MODEL,
            "Anthropic",
            "claude-oauth",
            true,
        ),
        route("claude-sonnet-5", "Anthropic", "claude-oauth", true),
    ];

    assert_eq!(
        provider_model_to_select_after_auth_with_configured_default(
            &activation,
            Some("claude-oauth:claude-sonnet-5"),
            Some(jcode_provider_core::DEFAULT_CLAUDE_MODEL),
            &routes,
        )
        .as_deref(),
        Some("claude-sonnet-5")
    );
}

#[test]
fn post_auth_model_selection_prefers_claude_oauth_flagship() {
    let activation = AuthActivationResult {
        provider_id: Some("claude".to_string()),
        provider_label: Some("Anthropic".to_string()),
        activated_model: None,
        expected_runtime: None,
        expected_catalog_namespace: None,
    };
    let routes = vec![
        route("claude-haiku-4-5", "Anthropic", "claude-oauth", true),
        route("claude-opus-4-8", "Anthropic", "claude-oauth", true),
        route("claude-opus-5", "Anthropic", "claude-oauth", true),
        route("claude-fable-5", "Anthropic", "claude-oauth", true),
    ];

    assert_eq!(
        provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
        Some("claude-opus-5")
    );
}

#[test]
fn post_auth_model_selection_prefers_openai_flagship_over_catalog_order() {
    let activation = AuthActivationResult {
        provider_id: Some("openai-api".to_string()),
        provider_label: Some("OpenAI".to_string()),
        activated_model: None,
        expected_runtime: None,
        expected_catalog_namespace: None,
    };
    let routes = vec![
        route("gpt-5.1", "OpenAI", "openai-api", true),
        route("gpt-5.5", "OpenAI", "openai-api", true),
        route("gpt-5.6-sol", "OpenAI", "openai-api", true),
    ];

    assert_eq!(
        provider_model_to_select_after_auth(&activation, None, &routes).as_deref(),
        Some("gpt-5.6-sol")
    );
}
