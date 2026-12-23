// Purpose: Check CLI model names, route display and the provider list.
// Invariants: Provider filters use typed API methods.
// Outbound module/file tree:
// src/cli/commands/tests/provider_listing.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── src/cli/commands/report_info.rs
// ├── src/cli/commands_tests.rs
// └── src/cli/provider_init.rs
use super::*;

#[test]
fn collect_cli_model_names_prefers_available_routes_and_dedupes() {
    let routes = vec![
        ModelRoute {
            catalog_metadata: None,
            model: "gpt-5.4".to_string(),
            provider: "OpenAI".to_string(),
            api_method: "openai-oauth".to_string(),
            available: true,
            detail: String::new(),
            cheapness: None,
            usage: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "gpt-5.4".to_string(),
            provider: "auto".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: String::new(),
            cheapness: None,
            usage: None,
        },
        ModelRoute {
            catalog_metadata: None,
            model: "openrouter models".to_string(),
            provider: "—".to_string(),
            api_method: "openrouter".to_string(),
            available: false,
            detail: "OPENROUTER_API_KEY not set".to_string(),
            cheapness: None,
            usage: None,
        },
    ];

    let models = collect_cli_model_names(
        &routes,
        vec!["gpt-5.4".to_string(), "claude-sonnet-4".to_string()],
    );

    assert_eq!(models, vec!["gpt-5.4", "claude-sonnet-4"]);
}

fn test_route(model: &str, provider: &str, api_method: &str) -> ModelRoute {
    ModelRoute {
        catalog_metadata: None,
        model: model.to_string(),
        provider: provider.to_string(),
        api_method: api_method.to_string(),
        available: true,
        detail: String::new(),
        cheapness: None,
        usage: None,
    }
}

#[test]
fn cli_route_display_uses_typed_api_methods() {
    assert_eq!(cli_api_method_display("openai-oauth"), "oauth");
    assert_eq!(cli_api_method_display("openai-api-key"), "api key");
    assert_eq!(
        cli_api_method_display("openai-compatible:cerebras"),
        "api key"
    );
    assert_eq!(cli_api_method_display("mock-auth:profile"), "mock-auth");
    assert_eq!(
        cli_route_provider_display("DeepSeek", "openrouter"),
        "OpenRouter/DeepSeek"
    );
}

#[test]
fn cli_provider_choice_filter_uses_typed_api_methods() {
    let routes = vec![
        test_route("claude-opus-4-6", "Anthropic", "claude-oauth"),
        test_route("claude-opus-4-6", "Anthropic", "claude-api"),
        test_route("gpt-5.5", "OpenAI", "openai-oauth"),
        test_route("gpt-5.5", "OpenAI", "openai-api-key"),
        test_route("gpt-5.6-pro[web]", "OpenAI", "chatgpt-web"),
        test_route("deepseek/deepseek-v4-pro", "auto", "openrouter"),
        test_route("grok-code-fast-1", "Copilot", "copilot"),
    ];

    let openai = filter_cli_model_routes_for_choice(
        &crate::cli::provider_init::ProviderChoice::Openai,
        &routes,
    );
    assert_eq!(openai.len(), 2);
    assert!(openai.iter().any(|route| matches!(
        route.api_method_kind(),
        crate::provider::ModelRouteApiMethod::OpenAIOAuth
    )));
    assert!(openai.iter().any(|route| {
        matches!(
            route.api_method_kind(),
            crate::provider::ModelRouteApiMethod::Other(ref value) if value == "chatgpt-web"
        )
    }));

    let claude = filter_cli_model_routes_for_choice(
        &crate::cli::provider_init::ProviderChoice::Claude,
        &routes,
    );
    assert_eq!(claude.len(), 2);
    assert!(
        claude
            .iter()
            .all(|route| route.api_method_kind().is_anthropic_credential_route())
    );
}

#[test]
fn collect_cli_model_names_falls_back_when_no_routes_are_available() {
    let routes = vec![ModelRoute {
        catalog_metadata: None,
        model: "claude-opus-4-6".to_string(),
        provider: "Anthropic".to_string(),
        api_method: "claude-oauth".to_string(),
        available: false,
        detail: "no credentials".to_string(),
        cheapness: None,
        usage: None,
    }];

    let models = collect_cli_model_names(&routes, vec!["gpt-5.4".to_string()]);

    assert_eq!(models, vec!["claude-opus-4-6", "gpt-5.4"]);
}

#[test]
fn list_cli_providers_includes_auto_and_openai() {
    let providers = crate::cli::commands::report_info::list_cli_providers();
    assert!(providers.iter().any(|provider| provider.id == "auto"));
    assert!(providers.iter().any(|provider| {
        provider.id == "openai"
            && provider.display_name == "OpenAI"
            && provider.auth_kind.as_deref() == Some("OAuth")
    }));
    assert!(providers.iter().any(|provider| provider.id == "groq"));
    assert!(providers.iter().any(|provider| provider.id == "xai"));
}

#[test]
fn list_cli_providers_includes_conifer() {
    let providers = crate::cli::commands::report_info::list_cli_providers();
    let conifer = providers
        .iter()
        .find(|provider| provider.id == "conifer")
        .expect("Conifer should be discoverable through `provider list`");

    assert_eq!(conifer.display_name, "Conifer");
    assert_eq!(conifer.auth_kind.as_deref(), Some("API key"));
}
