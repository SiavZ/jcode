// Purpose: Exercise the login, route, saved provider and configuration vocabulary across billing modes.
// Invariants: Keep explicit model overrides authoritative and preserve account and profile identity through restore.
// Outbound module/file tree:
// crates/jcode-base/src/provider/selection/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/selection.rs
// ├── crates/jcode-base/src/provider/selection/session.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── crates/jcode-provider-core/src/lib.rs
use super::*;

#[test]
fn login_provider_defaults_are_canonical_config_keys() {
    assert_eq!(
        MultiProvider::config_default_provider_for_login_provider(
            crate::provider_catalog::CLAUDE_LOGIN_PROVIDER,
        ),
        Some("claude")
    );
    assert_eq!(
        MultiProvider::config_default_provider_for_login_provider(
            crate::provider_catalog::OPENAI_LOGIN_PROVIDER,
        ),
        Some("openai")
    );
    assert_eq!(
        MultiProvider::config_default_provider_for_login_provider(
            crate::provider_catalog::OPENAI_API_LOGIN_PROVIDER,
        ),
        Some("openai")
    );
    assert_eq!(
        MultiProvider::config_default_provider_for_login_provider(
            crate::provider_catalog::OPENCODE_LOGIN_PROVIDER,
        ),
        Some("opencode")
    );
    assert_eq!(
        MultiProvider::config_default_provider_for_login_provider(
            crate::provider_catalog::AZURE_LOGIN_PROVIDER,
        ),
        None
    );
}

#[test]
fn default_model_selection_preserves_route_identity_state_space() {
    for (bare, api_method, provider, expected_spec, expected_provider_key) in [
        (
            "gpt-5.5",
            "openai-oauth",
            "OpenAI",
            "openai-oauth:gpt-5.5",
            Some("openai-oauth"),
        ),
        (
            "gpt-5.5",
            "openai-api-key",
            "OpenAI",
            "openai-api:gpt-5.5",
            Some("openai-api"),
        ),
        (
            "claude-opus-4-6",
            "claude-oauth",
            "Anthropic",
            "claude-oauth:claude-opus-4-6",
            Some("claude-oauth"),
        ),
        (
            "claude-opus-4-6",
            "claude-api",
            "Anthropic",
            "claude-api:claude-opus-4-6",
            Some("claude-api"),
        ),
        (
            "glm-51-nvfp4",
            "openai-compatible:comtegra",
            "Comtegra GPU Cloud",
            "glm-51-nvfp4",
            Some("comtegra"),
        ),
        (
            "claude-sonnet-4-6",
            "copilot",
            "Copilot",
            "copilot:claude-sonnet-4-6",
            Some("copilot"),
        ),
    ] {
        let selection =
            MultiProvider::default_model_selection_from_route(bare, api_method, provider);
        assert_eq!(selection.model_spec, expected_spec, "{api_method}");
        assert_eq!(
            selection.provider_key.as_deref(),
            expected_provider_key,
            "{api_method}"
        );
    }
}

#[test]
fn session_model_route_identity_helpers_preserve_auth_mode_and_profiles() {
    for (request, provider_name, previous_key, expected_key) in [
        ("openai-api:gpt-5.5", "OpenAI", None, Some("openai-api")),
        ("openai-oauth:gpt-5.5", "OpenAI", None, Some("openai-oauth")),
        (
            "claude-api:claude-opus-4-6",
            "Anthropic",
            None,
            Some("claude-api"),
        ),
        (
            "claude-oauth:claude-opus-4-6",
            "Anthropic",
            None,
            Some("claude-oauth"),
        ),
        (
            "cerebras:qwen-3-235b-a22b-instruct-2507",
            "OpenRouter",
            None,
            Some("cerebras"),
        ),
        ("gpt-5.5", "OpenAI", Some("openai-api"), Some("openai-api")),
        (
            "claude-opus-4-6",
            "Anthropic",
            Some("claude-api"),
            Some("claude-api"),
        ),
        (
            "qwen-3-235b-a22b-instruct-2507",
            "OpenRouter",
            Some("cerebras"),
            Some("cerebras"),
        ),
    ] {
        assert_eq!(
            MultiProvider::session_provider_key_after_model_switch(
                request,
                provider_name,
                previous_key,
            )
            .as_deref(),
            expected_key,
            "{request} via {provider_name:?}"
        );
    }

    for (model, provider_key, expected_request) in [
        ("gpt-5.5", Some("openai-api"), "openai-api:gpt-5.5"),
        // A bare provider key means "auto credential", not "OAuth". It must
        // route to the provider without pinning, so the runtime can still
        // fall back to a configured API key when OAuth is unusable.
        ("gpt-5.5", Some("openai"), "openai:gpt-5.5"),
        (
            "claude-opus-4-6",
            Some("claude-api"),
            "claude-api:claude-opus-4-6",
        ),
        ("claude-opus-4-6", Some("claude"), "claude:claude-opus-4-6"),
        (
            "qwen-3-235b-a22b-instruct-2507",
            Some("cerebras"),
            "cerebras:qwen-3-235b-a22b-instruct-2507",
        ),
        ("openai-api:gpt-5.5", Some("openai"), "openai-api:gpt-5.5"),
    ] {
        assert_eq!(
            MultiProvider::model_switch_request_for_session_model(model, provider_key),
            expected_request,
            "restore {model:?} with {provider_key:?}"
        );
    }

    assert_eq!(
        MultiProvider::model_switch_request_for_session_route(
            "openrouter/owl-alpha",
            Some("openrouter"),
            Some("openrouter"),
        ),
        "openrouter:openrouter/owl-alpha"
    );
    assert_eq!(
        MultiProvider::model_switch_request_for_session_route(
            "nvidia/example",
            Some("openai-compatible:nvidia-nim"),
            Some("openai-compatible:nvidia-nim"),
        ),
        "nvidia-nim:nvidia/example"
    );
}

#[test]
fn session_route_explicit_model_override_wins_over_inherited_transport() {
    for (model, inherited_route) in [
        ("openai-api:gpt-5.5", "claude-api"),
        ("claude-oauth:claude-opus-4-6", "openai-api"),
        ("openrouter:z-ai/glm-5.3", "claude-api"),
        ("cerebras:qwen-3-235b-a22b-instruct-2507", "claude-api"),
    ] {
        assert_eq!(
            MultiProvider::model_switch_request_for_session_route(
                model,
                Some(inherited_route),
                Some(inherited_route),
            ),
            model,
            "worker override {model} must not inherit {inherited_route}",
        );
    }
}

#[test]
fn bare_session_provider_key_restores_auto_credential_not_oauth_pin() {
    // `derive_session_provider_key` writes the bare provider name (`claude`
    // / `openai`) for every Anthropic/OpenAI session, including ones running
    // in automatic credential mode. Restoring those as `claude-oauth:` /
    // `openai-oauth:` hard-pinned OAuth, which disabled the runtime's
    // API-key fallback: once the stored refresh token was revoked, every
    // turn failed with "OAuth token is expired and refresh failed" even
    // though a working API key was configured.
    //
    // A bare key must therefore emit a non-pinning prefix, i.e. exactly the
    // prefixes `AuthRoute::parse_explicit_credential_prefix` rejects.
    for (model, provider_key, expected_request) in [
        ("claude-opus-5", Some("claude"), "claude:claude-opus-5"),
        ("claude-opus-5", Some("anthropic"), "claude:claude-opus-5"),
        ("gpt-5.5", Some("openai"), "openai:gpt-5.5"),
    ] {
        let request = MultiProvider::model_switch_request_for_session_model(model, provider_key);
        assert_eq!(
            request, expected_request,
            "bare {provider_key:?} must not pin a credential"
        );

        let (prefix, _) = request.split_once(':').expect("prefixed request");
        assert!(
            jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix).is_none(),
            "{prefix} must stay non-pinning so auto OAuth->API-key fallback survives"
        );
    }

    // A session that only knows the bare key goes through the same path.
    assert_eq!(
        MultiProvider::model_switch_request_for_session_route(
            "claude-opus-5",
            Some("claude"),
            None,
        ),
        "claude:claude-opus-5"
    );
    // An explicit persisted route still pins, so a deliberate API-key or
    // OAuth choice is never downgraded to auto.
    assert_eq!(
        MultiProvider::model_switch_request_for_session_route(
            "claude-opus-5",
            Some("claude"),
            Some("claude-api"),
        ),
        "claude-api:claude-opus-5"
    );
    assert_eq!(
        MultiProvider::model_switch_request_for_session_route(
            "claude-opus-5",
            Some("claude"),
            Some("claude-oauth"),
        ),
        "claude-oauth:claude-opus-5"
    );
}

#[test]
fn session_provider_key_picker_vocabulary_preserves_auth_mode_without_route() {
    // The structured model-route picker persists `RuntimeKey::stable_id()`
    // values (`anthropic-api-key`, `openai-oauth`, ...). When a child/forked
    // session inherits only `provider_key` without `route_api_method`, the
    // reconstruction helpers must still recover the exact OAuth-vs-API-key
    // route instead of dropping to Auto (which prefers OAuth) and silently
    // shifting an API-key user onto the subscription.
    for (model, provider_key, expected_request) in [
        (
            "claude-opus-4-8",
            Some("anthropic-api-key"),
            "claude-api:claude-opus-4-8",
        ),
        (
            "claude-opus-4-8",
            Some("claude-oauth"),
            "claude-oauth:claude-opus-4-8",
        ),
        ("gpt-5.5", Some("openai-api-key"), "openai-api:gpt-5.5"),
        ("gpt-5.5", Some("openai-oauth"), "openai-oauth:gpt-5.5"),
    ] {
        assert_eq!(
            MultiProvider::model_switch_request_for_session_model(model, provider_key),
            expected_request,
            "restore {model:?} with picker provider_key {provider_key:?}"
        );
    }

    // The same picker vocabulary must be recognized as matching its provider
    // so an auth-change rewrite keeps the persisted key instead of
    // overwriting it with the canonical name (losing the auth mode).
    for (model, provider_name, previous_key, expected_key) in [
        (
            "claude-opus-4-8",
            "Anthropic",
            Some("anthropic-api-key"),
            Some("anthropic-api-key"),
        ),
        (
            "gpt-5.5",
            "OpenAI",
            Some("openai-api-key"),
            Some("openai-api-key"),
        ),
    ] {
        assert_eq!(
            MultiProvider::session_provider_key_after_model_switch(
                model,
                provider_name,
                previous_key,
            )
            .as_deref(),
            expected_key,
            "{model:?} via {provider_name:?} keeps picker key {previous_key:?}"
        );
    }
}

#[test]
fn route_defaults_are_derived_consistently() {
    let copilot = MultiProvider::default_model_selection_from_route(
        "gpt-5.1-codex",
        "copilot",
        "GitHub Copilot",
    );
    assert_eq!(copilot.model_spec, "copilot:gpt-5.1-codex");
    assert_eq!(copilot.provider_key.as_deref(), Some("copilot"));

    let bedrock = MultiProvider::default_model_selection_from_route(
        "arn:aws:bedrock:us-east-1:123:inference-profile/foo",
        "bedrock",
        "AWS Bedrock",
    );
    assert_eq!(
        bedrock.model_spec,
        "bedrock:arn:aws:bedrock:us-east-1:123:inference-profile/foo"
    );
    assert_eq!(bedrock.provider_key.as_deref(), Some("bedrock"));

    let profile = MultiProvider::default_model_selection_from_route(
        "moonshot-v1-8k",
        "openai-compatible:kimi",
        "Kimi",
    );
    assert_eq!(profile.model_spec, "moonshot-v1-8k");
    assert_eq!(profile.provider_key.as_deref(), Some("kimi"));

    let openrouter = MultiProvider::default_model_selection_from_route(
        "claude-sonnet-4-5",
        "openrouter",
        "anthropic",
    );
    assert_eq!(
        openrouter.model_spec,
        "anthropic/claude-sonnet-4-5@anthropic"
    );
    assert_eq!(openrouter.provider_key.as_deref(), Some("openrouter"));

    let openrouter_openai =
        MultiProvider::default_model_selection_from_route("gpt-5.5", "openrouter", "OpenAI");
    assert_eq!(openrouter_openai.model_spec, "openai/gpt-5.5@OpenAI");
    assert_eq!(
        openrouter_openai.provider_key.as_deref(),
        Some("openrouter")
    );

    let antigravity = MultiProvider::default_model_selection_from_route(
        "gemini-4-neon-low",
        "https",
        "Antigravity",
    );
    assert_eq!(antigravity.model_spec, "antigravity:gemini-4-neon-low");
    assert_eq!(antigravity.provider_key.as_deref(), Some("antigravity"));
}

/// Regression for #2543: the official Antigravity ACP transport reports
/// `acp`, and `gemini-*` ids must keep the Antigravity runtime on picker
/// persistence and session restore instead of falling to Gemini.
#[test]
fn antigravity_acp_routes_keep_antigravity_identity() {
    for method in ["acp", "cli", "https"] {
        let selection = MultiProvider::default_model_selection_from_route(
            "gemini-4-carbon",
            method,
            "Antigravity",
        );
        assert_eq!(selection.model_spec, "antigravity:gemini-4-carbon");
        assert_eq!(selection.provider_key.as_deref(), Some("antigravity"));

        for provider_key in [Some("antigravity"), Some("Antigravity")] {
            assert_eq!(
                MultiProvider::model_switch_request_for_session_route(
                    "gemini-4-carbon",
                    provider_key,
                    Some(method),
                ),
                "antigravity:gemini-4-carbon",
                "restore via {method} with {provider_key:?}"
            );
        }
    }
}

#[test]
fn config_provider_resolution_handles_all_config_namespaces() {
    let mut cfg = crate::config::Config::default();
    cfg.providers.insert(
        "my-api".to_string(),
        crate::config::NamedProviderConfig::default(),
    );

    assert_eq!(
        MultiProvider::resolve_config_provider_selection("claude", &cfg)
            .map(|selection| selection.active_provider()),
        Some(ActiveProvider::Claude)
    );
    assert_eq!(
        MultiProvider::resolve_config_provider_selection("kimi", &cfg)
            .map(|selection| selection.active_provider()),
        Some(ActiveProvider::OpenRouter)
    );
    assert_eq!(
        MultiProvider::resolve_config_provider_selection("my-api", &cfg)
            .map(|selection| selection.active_provider()),
        Some(ActiveProvider::OpenRouter)
    );
    assert!(MultiProvider::resolve_config_provider_selection("unknown", &cfg).is_none());
}
