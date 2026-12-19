// Purpose: Check provider label matching, flagship recommendations, route restoration and runtime key serialization.
// Invariants: Direct profiles stay distinct from aggregator routes. Unrecognized methods and Claude Code instances must round-trip without losing identity.
// Outbound module/file tree:
// crates/jcode-provider-core/src/route_tests.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/fallback_pick.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models/offline.rs
// ├── crates/jcode-provider-core/src/route_labels.rs
// ├── crates/jcode-provider-core/src/route_method.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn model_route_api_method_parser_keeps_profile_identity() {
    assert_eq!(
        ModelRouteApiMethod::parse("openai-compatible:cerebras"),
        ModelRouteApiMethod::OpenAiCompatible {
            profile_id: Some("cerebras".to_string())
        }
    );
    assert!(
        ModelRouteApiMethod::parse("openai-compatible:cerebras")
            .matches_openai_compatible_profile("CEREBRAS")
    );
    assert_eq!(
        ModelRouteApiMethod::parse("openai-api"),
        ModelRouteApiMethod::OpenAIApiKey
    );
    assert_eq!(
        ModelRouteApiMethod::parse("claude-api"),
        ModelRouteApiMethod::AnthropicApiKey
    );
    assert_eq!(
        ModelRouteApiMethod::parse("grok-build-acp"),
        ModelRouteApiMethod::GrokBuild
    );
    assert_eq!(
        ModelRouteApiMethod::parse("grok-build"),
        ModelRouteApiMethod::GrokBuild
    );
}

#[test]
fn model_route_provider_label_matching_uses_aliases_without_substring_false_positives() {
    assert!(model_route_provider_labels_match("Anthropic", "Claude"));
    assert!(model_route_provider_labels_match("auto", "OpenRouter"));
    assert!(model_route_provider_labels_match(
        "GitHub Copilot",
        "Copilot"
    ));
    assert!(model_route_provider_labels_match("AWS Bedrock", "Bedrock"));
    assert!(!model_route_provider_labels_match(
        "OpenRouter/OpenAI",
        "OpenAI"
    ));
    assert!(!model_route_provider_labels_match("OpenAI", "OpenRouter"));
    assert!(!model_route_provider_labels_match("", ""));
    assert!(!model_route_provider_labels_related("OpenAI", ""));
}

#[test]
fn model_route_provider_key_matching_prefers_explicit_route_key() {
    assert!(model_route_provider_matches_key(
        Some("cerebras"),
        "Cerebras Cloud",
        "CEREBRAS"
    ));
    assert!(model_route_provider_matches_key(
        None,
        "Anthropic",
        "Claude"
    ));
    assert!(!model_route_provider_matches_key(
        Some("cerebras"),
        "Cerebras",
        "groq"
    ));
}

#[test]
fn model_route_provider_key_matching_folds_dual_auth_vocabularies() {
    // `default_provider = "anthropic-api"` and a route keyed `claude-api`
    // are two spellings of the same Anthropic API-key route, so they must
    // match even though their raw forms normalize differently.
    assert!(model_route_provider_matches_key(
        Some("claude-api"),
        "Anthropic",
        "anthropic-api",
    ));
    assert!(model_route_provider_matches_key(
        Some("anthropic-api-key"),
        "Anthropic",
        "claude-api",
    ));
    assert!(model_route_provider_matches_key(
        Some("openai-api"),
        "OpenAI",
        "openai-api-key",
    ));

    // The fold must NOT collapse the OAuth-vs-API distinction: an API-key
    // default must not light up the OAuth route (and vice versa).
    assert!(!model_route_provider_matches_key(
        Some("claude-oauth"),
        "Anthropic",
        "anthropic-api",
    ));
    assert!(!model_route_provider_matches_key(
        Some("openai-oauth"),
        "OpenAI",
        "openai-api",
    ));

    // A bare provider default pins no credential, so it keeps the historical
    // auth-method-agnostic behavior: it matches either dual-auth route via
    // the label fallback (model identity still narrows the picker default).
    assert!(model_route_provider_matches_key(
        Some("claude-oauth"),
        "Anthropic",
        "claude",
    ));
    assert!(model_route_provider_matches_key(
        Some("claude-api"),
        "Anthropic",
        "claude",
    ));
}

#[test]
fn model_route_recommendation_policy_is_provider_aware() {
    assert!(model_route_metadata_is_recommended(
        DEFAULT_OPENAI_MODEL,
        "OpenAI",
        "openai-oauth",
        true
    ));
    assert!(!model_route_metadata_is_recommended(
        DEFAULT_OPENAI_MODEL,
        "OpenAI",
        "openai-api-key",
        true
    ));
    assert!(!model_route_metadata_is_recommended(
        DEFAULT_OPENAI_MODEL,
        "Copilot",
        "copilot",
        true
    ));
    assert!(!model_route_metadata_is_recommended(
        DEFAULT_OPENAI_MODEL,
        "OpenAI",
        "openai-oauth",
        false
    ));
    assert!(model_route_metadata_is_recommended(
        DEFAULT_CLAUDE_MODEL,
        "Anthropic",
        "claude-oauth",
        true
    ));
    assert!(model_route_metadata_is_recommended(
        DEFAULT_CLAUDE_MODEL,
        "Anthropic",
        "claude-api",
        true
    ));
    assert!(model_route_metadata_is_recommended(
        DEFAULT_CLAUDE_MODEL,
        "Anthropic",
        "claude-oauth",
        true
    ));
    assert!(model_route_metadata_is_recommended(
        DEFAULT_CLAUDE_MODEL,
        "Anthropic",
        "claude-api",
        true
    ));
    assert!(!model_route_metadata_is_recommended(
        DEFAULT_CLAUDE_MODEL,
        "Anthropic",
        "openrouter",
        true
    ));
    assert!(!model_route_metadata_is_recommended(
        "deepseek/deepseek-v4-pro",
        "auto",
        "openrouter",
        true
    ));
}

#[test]
fn runtime_key_distinguishes_openrouter_from_direct_compatible_profile() {
    assert_eq!(
        RuntimeKey::from_api_method(&ModelRouteApiMethod::parse("openrouter"), "auto"),
        RuntimeKey::OpenRouter
    );
    assert_eq!(
        RuntimeKey::from_api_method(
            &ModelRouteApiMethod::parse("openai-compatible:nvidia-nim"),
            "NVIDIA NIM",
        ),
        RuntimeKey::OpenAiCompatible {
            profile_id: Some("nvidia-nim".to_string())
        }
    );
}

#[test]
fn route_selection_preserves_runtime_identity_from_model_route() {
    let selection = RouteSelection::from_model_route(&ModelRoute {
        catalog_metadata: None,
        model: "openrouter/owl-alpha".to_string(),
        provider: "OpenRouter".to_string(),
        api_method: "openrouter".to_string(),
        available: true,
        detail: "https://openrouter.ai/api/v1".to_string(),
        usage: None,
        cheapness: None,
    });
    assert_eq!(selection.model, "openrouter/owl-alpha");
    assert_eq!(selection.runtime_key, RuntimeKey::OpenRouter);
    assert_eq!(selection.api_method, "openrouter");

    let selection = RouteSelection::from_model_route(&ModelRoute {
        catalog_metadata: None,
        model: "nvidia/example".to_string(),
        provider: "NVIDIA NIM".to_string(),
        api_method: "openai-compatible:nvidia-nim".to_string(),
        available: true,
        detail: "https://integrate.api.nvidia.com/v1".to_string(),
        usage: None,
        cheapness: None,
    });
    assert_eq!(
        selection.runtime_key,
        RuntimeKey::OpenAiCompatible {
            profile_id: Some("nvidia-nim".to_string())
        }
    );
    assert_eq!(selection.provider_label, "NVIDIA NIM");
}

#[test]
fn claude_code_routes_round_trip() {
    assert_eq!(
        ModelRouteApiMethod::parse("claude-code"),
        ModelRouteApiMethod::ClaudeCode { instance: None }
    );
    assert_eq!(
        ModelRouteApiMethod::parse("claude-code:Personal"),
        ModelRouteApiMethod::ClaudeCode {
            instance: Some("Personal".to_string())
        }
    );
    // The Claude auth alias table must not swallow Claude Code.
    assert!(!ModelRouteApiMethod::parse("claude-code").is_anthropic_credential_route());
    assert_eq!(
        ModelRouteApiMethod::parse("claude"),
        ModelRouteApiMethod::ClaudeOAuth
    );
    assert!(crate::auth_mode::AuthRoute::parse("claude-code").is_none());

    for (api_method, instance) in [("claude-code", None), ("claude-code:work", Some("work"))] {
        let selection = RouteSelection::from_model_route(&ModelRoute {
            catalog_metadata: None,
            model: "claude-opus-4-8".to_string(),
            provider: "Claude Code".to_string(),
            api_method: api_method.to_string(),
            available: true,
            detail: String::new(),
            cheapness: None,
            usage: None,
        });
        assert_eq!(
            selection.runtime_key,
            RuntimeKey::ClaudeCode {
                instance: instance.map(str::to_string)
            }
        );
        assert_eq!(selection.runtime_key.stable_id(), api_method);
        assert_eq!(selection.routed_model_spec(), "claude-code:claude-opus-4-8");
        let json = serde_json::to_value(&selection.runtime_key).expect("serialize");
        let decoded: RuntimeKey = serde_json::from_value(json).expect("deserialize");
        assert_eq!(decoded, selection.runtime_key);
    }
    assert_eq!(
        claude_code_model_spec("claude-code:claude-opus-4-8"),
        "claude-code:claude-opus-4-8"
    );
    assert_eq!(claude_code_api_method(Some("work")), "claude-code:work");
    assert_eq!(claude_code_api_method(None), "claude-code");
}

#[test]
fn grok_build_route_selection_is_a_first_class_runtime() {
    let selection = RouteSelection::from_model_route(&ModelRoute {
        catalog_metadata: None,
        model: "grok-4.6".to_string(),
        provider: "Grok Build".to_string(),
        api_method: "grok-build-acp".to_string(),
        available: true,
        detail: "Grok Build subscription via Jcode-managed ACP".to_string(),
        cheapness: None,
        usage: None,
    });
    assert_eq!(selection.runtime_key, RuntimeKey::GrokBuild);
    assert_eq!(selection.runtime_key.stable_id(), "grok-build");
    assert_eq!(selection.routed_model_spec(), "grok-build:grok-4.6");

    let prefixed = RouteSelection::from_model_route(&ModelRoute {
        catalog_metadata: None,
        model: "grok-build:grok-4.6".to_string(),
        provider: "Grok Build".to_string(),
        api_method: "grok-build-acp".to_string(),
        available: true,
        detail: String::new(),
        cheapness: None,
        usage: None,
    });
    assert_eq!(prefixed.routed_model_spec(), "grok-build:grok-4.6");
}

#[test]
fn runtime_key_other_is_internally_tagged_wire_safe() {
    // Internally tagged newtype `Other(String)` cannot be serialized by
    // serde. The struct variant is the wire form used by SetRoute.
    let key = RuntimeKey::Other {
        method: "custom-acp".to_string(),
    };
    let json = serde_json::to_value(&key).expect("Other must serialize");
    assert_eq!(json["kind"], "other");
    assert_eq!(json["method"], "custom-acp");
    let decoded: RuntimeKey = serde_json::from_value(json).expect("Other must deserialize");
    assert_eq!(
        decoded,
        RuntimeKey::Other {
            method: "custom-acp".to_string()
        }
    );
}

#[test]
fn grok_build_runtime_key_is_internally_tagged_wire_safe() {
    let json = serde_json::to_value(&RuntimeKey::GrokBuild).expect("GrokBuild must serialize");
    assert_eq!(json, serde_json::json!({"kind": "grok-build"}));
    let decoded: RuntimeKey = serde_json::from_value(json).expect("GrokBuild must deserialize");
    assert_eq!(decoded, RuntimeKey::GrokBuild);
}

#[test]
fn antigravity_acp_switch_preserves_runtime_for_shared_model_names() {
    for method in ["acp", "cli", "https"] {
        let route = ModelRoute {
            catalog_metadata: None,
            model: "gemini-future".into(),
            provider: "Antigravity".into(),
            api_method: method.into(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        };
        let selection = RouteSelection::from_model_route(&route);
        assert_eq!(selection.runtime_key, RuntimeKey::Antigravity);
        assert_eq!(selection.routed_model_spec(), "antigravity:gemini-future");
        assert_eq!(selection.api_method, method);
    }
    assert_ne!(
        RuntimeKey::from_api_method(&ModelRouteApiMethod::parse("acp"), "Other Agent"),
        RuntimeKey::Antigravity
    );
}

/// #2543: every typed consumer of an Antigravity ACP route (catalog
/// validation, session restore, fallback ranking) must see the Antigravity
/// method, never `Other("acp")`, while a generic ACP agent stays generic.
#[test]
fn antigravity_acp_api_method_parses_as_antigravity_only_in_provider_context() {
    for method in ["acp", "ACP", "cli", "https"] {
        for provider in ["Antigravity", "antigravity"] {
            assert_eq!(
                ModelRouteApiMethod::parse_for_provider(method, provider),
                ModelRouteApiMethod::Antigravity,
                "{method} via {provider}"
            );
        }
        let route = ModelRoute {
            catalog_metadata: None,
            model: "gemini-4-carbon".into(),
            provider: "Antigravity".into(),
            api_method: method.into(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        };
        assert_eq!(route.api_method_kind(), ModelRouteApiMethod::Antigravity);
        assert_eq!(
            crate::route_pool_key_for_provider(method, "Antigravity").as_deref(),
            Some("antigravity")
        );
    }
    for provider in ["Other Agent", "Gemini", ""] {
        assert_eq!(
            ModelRouteApiMethod::parse_for_provider("acp", provider),
            ModelRouteApiMethod::Other("acp".into())
        );
    }
    assert_eq!(
        ModelRouteApiMethod::parse_for_provider("claude-oauth", "Antigravity"),
        ModelRouteApiMethod::ClaudeOAuth
    );
}
