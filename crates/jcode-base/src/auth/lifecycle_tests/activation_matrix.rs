// Purpose: Walk direct login descriptors and check runtime activation, switch prefixes and managed routes.
// Invariants: Isolate persisted configuration and require the expected identity and catalog namespace for each supported login.
// Outbound module/file tree:
// crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/lifecycle/types.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn direct_login_provider_activation_sets_runtime_identity_and_active_provider() {
    // Sandbox JCODE_HOME so activation's env-file credential sync (#453)
    // cannot read the developer's real ~/.config/jcode/*.env files and
    // leak keys into this process during the matrix run.
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");

    for (provider, runtime, active) in [
        ("claude", "claude", "claude"),
        ("claude-api", "claude-api", "claude"),
        ("openai", "openai", "openai"),
        ("openai-api", "openai-api", "openai"),
        ("openrouter", "openrouter", "openrouter"),
        ("jcode", "jcode", "openrouter"),
        ("grok-build", "grok-build", "openrouter"),
        ("bedrock", "bedrock", "bedrock"),
        ("cursor", "cursor", "cursor"),
        ("copilot", "copilot", "copilot"),
        ("gemini", "gemini", "gemini"),
        ("antigravity", "antigravity", "antigravity"),
    ] {
        crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
        crate::env::remove_var("JCODE_ACTIVE_PROVIDER");
        crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");

        let activation = activate_auth_change(&AuthActivationRequest::new(
            None,
            Some(AuthChanged::new(provider)),
        ));

        assert_eq!(activation.provider_id.as_deref(), Some(provider));
        assert_eq!(
            jcode_env::var("JCODE_RUNTIME_PROVIDER").as_deref(),
            Ok(runtime)
        );
        assert_eq!(
            jcode_env::var("JCODE_ACTIVE_PROVIDER").as_deref(),
            Ok(active)
        );
        assert_eq!(
            jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT").as_deref(),
            Ok("1")
        );
    }
}

#[test]
fn direct_login_provider_descriptor_matrix_has_full_lifecycle_parity() {
    // Sandbox JCODE_HOME for the same reason as the activation matrix
    // above: keep the #453 credential sync away from real env files.
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");

    let mut covered = Vec::new();
    for provider in crate::provider_catalog::login_providers() {
        let Some((normalized, runtime, active, switch_prefix)) = (match provider.target {
            crate::provider_catalog::LoginProviderTarget::Jcode => {
                Some(("jcode", "jcode", "openrouter", ""))
            }
            crate::provider_catalog::LoginProviderTarget::GrokBuild => {
                Some(("grok-build", "grok-build", "openrouter", "grok-build"))
            }
            crate::provider_catalog::LoginProviderTarget::ClaudeCode => {
                Some(("claude-code", "claude-code", "claude-code", "claude-code"))
            }
            crate::provider_catalog::LoginProviderTarget::Claude => {
                Some(("claude", "claude", "claude", "claude-oauth"))
            }
            crate::provider_catalog::LoginProviderTarget::ClaudeApiKey => {
                Some(("claude-api", "claude-api", "claude", "claude-api"))
            }
            crate::provider_catalog::LoginProviderTarget::OpenAi => {
                Some(("openai", "openai", "openai", "openai-oauth"))
            }
            crate::provider_catalog::LoginProviderTarget::OpenAiApiKey => {
                Some(("openai-api", "openai-api", "openai", "openai-api"))
            }
            crate::provider_catalog::LoginProviderTarget::OpenRouter => {
                Some(("openrouter", "openrouter", "openrouter", "openrouter"))
            }
            crate::provider_catalog::LoginProviderTarget::Bedrock => {
                Some(("bedrock", "bedrock", "bedrock", "bedrock"))
            }
            crate::provider_catalog::LoginProviderTarget::Cursor => {
                Some(("cursor", "cursor", "cursor", "cursor"))
            }
            crate::provider_catalog::LoginProviderTarget::Copilot => {
                Some(("copilot", "copilot", "copilot", "copilot"))
            }
            crate::provider_catalog::LoginProviderTarget::Gemini => {
                Some(("gemini", "gemini", "gemini", "gemini"))
            }
            crate::provider_catalog::LoginProviderTarget::Antigravity => {
                Some(("antigravity", "antigravity", "antigravity", "antigravity"))
            }
            _ => None,
        }) else {
            continue;
        };

        covered.push(provider.id);
        assert_eq!(
            normalized_auth_provider_id(Some(provider.id)),
            Some(normalized),
            "{} descriptor id must normalize into the auth lifecycle",
            provider.id
        );
        for alias in provider.aliases {
            assert_eq!(
                normalized_auth_provider_id(Some(alias)),
                Some(normalized),
                "{} alias `{}` must normalize into the same auth lifecycle provider",
                provider.id,
                alias
            );
        }
        assert_eq!(
            provider_display_label(Some(provider.id)).as_deref(),
            Some(provider.display_name),
            "{} descriptor display label must be user-visible auth label",
            provider.id
        );

        crate::env::remove_var("JCODE_RUNTIME_PROVIDER");
        crate::env::remove_var("JCODE_ACTIVE_PROVIDER");
        crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");

        let activation = activate_auth_change(&AuthActivationRequest::new(
            None,
            Some(AuthChanged::new(provider.id)),
        ));
        assert_eq!(activation.provider_id.as_deref(), Some(normalized));
        assert_eq!(
            activation.provider_label.as_deref(),
            Some(provider.display_name)
        );
        assert_eq!(
            jcode_env::var("JCODE_RUNTIME_PROVIDER").as_deref(),
            Ok(runtime)
        );
        assert_eq!(
            jcode_env::var("JCODE_ACTIVE_PROVIDER").as_deref(),
            Ok(active)
        );
        assert_eq!(
            jcode_env::var("JCODE_INITIAL_PROVIDER_EXPLICIT").as_deref(),
            Ok("1")
        );
        let expected_switch = if switch_prefix.is_empty() {
            "shared-model".to_string()
        } else {
            format!("{switch_prefix}:shared-model")
        };
        assert_eq!(
            activation.model_switch_request("ignored-runtime", "shared-model"),
            expected_switch,
            "{} direct auth model switch must preserve its canonical route identity",
            provider.id
        );
    }

    for expected in [
        "claude",
        "anthropic-api",
        "openai",
        "openai-api",
        "openrouter",
        "jcode",
        "grok-build",
        "bedrock",
        "cursor",
        "copilot",
        "gemini",
        "antigravity",
    ] {
        assert!(
            covered.contains(&expected),
            "direct provider parity matrix did not cover {expected}: {covered:?}"
        );
    }
}

#[test]
fn model_switch_request_prefixes_openai_compatible_profiles_with_profile_id() {
    assert_eq!(
        model_switch_request_for_provider_id(Some("cerebras"), "mock-auth", "llama3.1-8b"),
        "cerebras:llama3.1-8b"
    );
    assert_eq!(
        model_switch_request_for_provider_id(Some("cerebras"), "openrouter", "llama3.1-8b"),
        "cerebras:llama3.1-8b"
    );
}

#[test]
fn model_switch_request_is_provider_explicit_for_all_auth_providers() {
    for (provider, expected) in [
        ("claude", "claude-oauth:shared-model"),
        ("anthropic", "claude-oauth:shared-model"),
        ("anthropic-api", "claude-api:shared-model"),
        ("openai", "openai-oauth:shared-model"),
        ("openai-api", "openai-api:shared-model"),
        ("openrouter", "openrouter:shared-model"),
        ("jcode", "shared-model"),
        ("azure-openai", "openrouter:shared-model"),
        ("bedrock", "bedrock:shared-model"),
        ("cursor", "cursor:shared-model"),
        ("copilot", "copilot:shared-model"),
        ("gemini", "gemini:shared-model"),
        ("antigravity", "antigravity:shared-model"),
        ("cerebras", "cerebras:shared-model"),
    ] {
        assert_eq!(
            model_switch_request_for_provider_id(Some(provider), "mock-auth", "shared-model"),
            expected,
            "{provider} auth switch request must route explicitly so duplicate model IDs cannot select the wrong provider"
        );
    }
}

#[test]
fn jcode_auth_lifecycle_matches_only_managed_subscription_routes() {
    let activation = AuthActivationResult {
        provider_id: Some("jcode".to_string()),
        provider_label: Some("Jcode Subscription".to_string()),
        activated_model: Some("gpt-5.5".to_string()),
        expected_runtime: Some("jcode-subscription".to_string()),
        expected_catalog_namespace: Some("jcode-subscription".to_string()),
    };
    let routes = vec![
        route("gpt-5.5", "OpenRouter", "openrouter", true),
        route(
            "gpt-5.5",
            "Jcode Subscription",
            crate::subscription_catalog::JCODE_ROUTE_API_METHOD,
            true,
        ),
    ];

    let report = validate_catalog_invariants(&activation, Some("gpt-5.5"), &routes);
    assert!(
        report.ok(),
        "canonical Jcode route should match: {report:?}"
    );
    assert_eq!(report.selectable_provider_routes, 1);
    assert_eq!(
        report.route_sample,
        vec![format!(
            "`gpt-5.5` via {}",
            crate::subscription_catalog::JCODE_ROUTE_API_METHOD
        )]
    );
    assert_eq!(
        activation.model_switch_request("Jcode Subscription", "gpt-5.5"),
        "gpt-5.5"
    );
}
