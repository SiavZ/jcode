// Purpose: Check how flags and saved sessions select the first model.
// Invariants: A session without a chosen model gives no model request.
// Outbound module/file tree:
// src/cli/dispatch/tests/model_selection.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: clap [test]
// ├── external: std [test]
// ├── external: toml [test]
// └── src/cli/dispatch_tests.rs
use super::*;

#[test]
fn client_initial_model_spec_formats_provider_and_model_for_running_server() {
    assert_eq!(
        client_initial_model_spec(
            &ProviderChoice::Openrouter,
            Some("thinkingmachines/inkling-2-mini"),
            None,
        ),
        Some("openrouter:thinkingmachines/inkling-2-mini".to_string())
    );
    assert_eq!(
        client_initial_model_spec(&ProviderChoice::Auto, Some("gpt-5.4"), None),
        Some("gpt-5.4".to_string())
    );
    assert_eq!(
        client_initial_model_spec(
            &ProviderChoice::Openrouter,
            Some("openrouter:thinkingmachines/inkling-2-mini"),
            None,
        ),
        Some("openrouter:thinkingmachines/inkling-2-mini".to_string())
    );
    assert_eq!(
        client_initial_model_spec(&ProviderChoice::Auto, Some("my-model"), Some("my-profile")),
        Some("my-profile:my-model".to_string())
    );
    assert_eq!(
        client_initial_model_spec(&ProviderChoice::Openrouter, None, None),
        None
    );
}

#[test]
fn provider_profile_transport_follows_profile_type() {
    // Issue #1560: --provider-profile forced OpenAI-compatible for every profile.
    let config: crate::config::Config = toml::from_str(
        r#"
[providers.fcc-anthropic]
type = "anthropic-compatible"
base_url = "http://127.0.0.1:8082/v1"
auth = "none"

[providers.local-openai]
type = "openai-compatible"
base_url = "http://127.0.0.1:8000/v1"
auth = "none"
"#,
    )
    .expect("valid config");

    assert!(matches!(
        provider_choice_for_named_profile_in("fcc-anthropic", &config),
        ProviderChoice::AnthropicApi
    ));
    assert!(matches!(
        provider_choice_for_named_profile_in("local-openai", &config),
        ProviderChoice::OpenaiCompatible
    ));
    assert!(matches!(
        provider_choice_for_named_profile_in("missing", &config),
        ProviderChoice::OpenaiCompatible
    ));
}

#[test]
fn model_from_session_skips_sessions_with_no_chosen_model() {
    assert_eq!(
        model_request_for_saved_route(None, Some("claude"), None),
        None
    );
    assert_eq!(
        model_request_for_saved_route(Some("unknown"), Some("claude"), None),
        None
    );
    assert_eq!(model_request_for_saved_route(Some("  "), None, None), None);
}

#[test]
fn model_from_session_keeps_the_saved_route() {
    // An `@provider` pin is an OpenRouter route whatever the stale key says.
    assert_eq!(
        model_request_for_saved_route(Some("z-ai/glm-5.2@Novita"), Some("openai-api"), None)
            .as_deref(),
        Some("openrouter:z-ai/glm-5.2@Novita"),
    );
    // The saved OAuth route survives instead of falling back to the default.
    assert_eq!(
        model_request_for_saved_route(
            Some("claude-opus-5-5"),
            Some("claude"),
            Some("claude-oauth")
        )
        .as_deref(),
        Some("claude-oauth:claude-opus-5-5"),
    );
}

#[test]
fn model_from_session_conflicts_with_resume_and_model() {
    use clap::Parser;
    // Rendering a clap error for this Args overflows the default 2 MiB test stack.
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(|| {
            assert!(
                Args::try_parse_from(["jcode", "--model-from-session", "x", "--resume", "y"])
                    .is_err()
            );
            assert!(
                Args::try_parse_from(["jcode", "--model-from-session", "x", "-m", "y"]).is_err()
            );
            let args = Args::try_parse_from(["jcode", "--no-update", "--model-from-session", "x"])
                .unwrap();
            assert_eq!(args.model_from_session.as_deref(), Some("x"));
        })
        .unwrap()
        .join()
        .unwrap();
}
