// Purpose: Check captured URLs, bearer renewal, model defaults, token parameters and endpoint overrides.
// Invariants: Honor advertised endpoints before model-name heuristics and confine token exchange to the loopback fixture.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/routing.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn should_keep_public_chat_endpoint_unchanged() {
    let provider = make_test_provider(Vec::new());

    assert_eq!(
        provider.inference_url(false),
        "https://api.githubcopilot.com/chat/completions"
    );
}

#[test]
fn should_keep_public_responses_endpoint_unchanged() {
    let provider = make_test_provider(Vec::new());

    assert_eq!(
        provider.inference_url(true),
        "https://api.githubcopilot.com/responses"
    );
}

#[test]
fn should_route_enterprise_chat_to_captured_endpoint() {
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();

    assert_eq!(
        provider.inference_url(false),
        "https://copilot-api.example.ghe.com/chat/completions"
    );
}

#[test]
fn should_route_enterprise_responses_to_captured_endpoint() {
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();

    assert_eq!(
        provider.inference_url(true),
        "https://copilot-api.example.ghe.com/responses"
    );
}

#[test]
fn should_keep_public_catalog_cache_filename_unchanged() {
    let provider = make_test_provider(Vec::new());

    assert_eq!(
        provider.persisted_catalog_filename(),
        "copilot_models_cache.json"
    );
}

#[test]
fn should_preserve_selected_enterprise_model_in_live_catalog() {
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();
    provider.set_model("gpt-6.1-sol").unwrap();
    let models: Vec<copilot_auth::CopilotModelInfo> = serde_json::from_value(json!([
        {"id": "claude-sonnet-5.5", "model_picker_enabled": true},
        {"id": "gpt-6.1-sol", "model_picker_enabled": true}
    ]))
    .unwrap();

    assert_eq!(provider.choose_catalog_default(&models), "gpt-6.1-sol");
}

#[test]
fn should_choose_available_enterprise_picker_model_when_legacy_default_is_missing() {
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();
    let models: Vec<copilot_auth::CopilotModelInfo> = serde_json::from_value(json!([
        {"id": "hidden-model"},
        {"id": "claude-sonnet-5.5", "model_picker_enabled": true}
    ]))
    .unwrap();

    assert_eq!(
        provider.choose_catalog_default(&models),
        "claude-sonnet-5.5"
    );
}

#[test]
fn should_choose_available_enterprise_model_when_no_picker_models_exist() {
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();
    let models: Vec<copilot_auth::CopilotModelInfo> =
        serde_json::from_value(json!([{"id": "gpt-6.1-sol"}])).unwrap();

    assert_eq!(provider.choose_catalog_default(&models), "gpt-6.1-sol");
}

#[test]
fn should_preserve_public_legacy_default_selection() {
    let provider = make_test_provider(Vec::new());
    provider.set_model("gpt-6.1-sol").unwrap();
    let models: Vec<copilot_auth::CopilotModelInfo> = serde_json::from_value(json!([
        {"id": "gpt-6.1-sol", "model_picker_enabled": true},
        {"id": "claude-opus-5.5", "model_picker_enabled": true}
    ]))
    .unwrap();

    // Upstream retired claude-opus-4.6, so the ranked flagship is a selectable ID.
    assert_eq!(provider.choose_catalog_default(&models), "claude-opus-5.5");
}

#[test]
fn should_refresh_expired_bearer_at_captured_enterprise_endpoint() {
    use std::io::{Read, Write};

    const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    const ACCEPT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(10);
    const RESPONSE_BODY: &str = r#"{"token":"refreshed-test-bearer","expires_at":4102444800}"#;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let request = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + REQUEST_TIMEOUT;
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "runtime did not contact the captured endpoint"
                    );
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                }
                Err(error) => panic!("failed to accept token exchange: {error}"),
            }
        };
        // macOS accepted sockets inherit the listener's non-blocking mode.
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(REQUEST_TIMEOUT)).unwrap();
        let mut received = Vec::new();
        let mut buffer = [0; 1024];
        while !received.windows(4).any(|window| window == b"\r\n\r\n") {
            let count = socket.read(&mut buffer).unwrap();
            assert_ne!(count, 0, "token exchange closed before sending headers");
            received.extend_from_slice(&buffer[..count]);
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            RESPONSE_BODY.len(),
            RESPONSE_BODY
        )
        .unwrap();
        String::from_utf8(received).unwrap()
    });
    let mut provider = make_test_provider(Vec::new());
    provider.endpoints =
        copilot_auth::CopilotEndpoints::from_enterprise_url(Some("example.ghe.com")).unwrap();
    provider.endpoints.token_url = format!("http://{address}/api/v3/copilot_internal/v2/token");
    provider.client = reqwest::Client::builder()
        .no_proxy()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .unwrap();
    *provider.bearer_token.blocking_write() = Some(copilot_auth::CopilotApiToken {
        token: "expired-test-bearer".to_string(),
        expires_at: 0,
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    runtime.block_on(provider.get_bearer_token()).unwrap();

    assert_eq!(
        request.join().unwrap().lines().next(),
        Some("GET /api/v3/copilot_internal/v2/token HTTP/1.1")
    );
}

#[test]
fn gpt5_copilot_models_use_max_completion_tokens() {
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model("gpt-5.4"),
        "max_completion_tokens"
    );
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model(" GPT-5.4-pro "),
        "max_completion_tokens"
    );
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model("gpt-5.3-codex"),
        "max_completion_tokens"
    );
}

#[test]
fn non_gpt5_copilot_models_keep_max_tokens() {
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model("claude-sonnet-4.6"),
        "max_tokens"
    );
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model("gemini-3-pro-preview"),
        "max_tokens"
    );
    assert_eq!(
        CopilotApiProvider::max_token_parameter_for_model("gpt-4.1"),
        "max_tokens"
    );
}

#[test]
fn only_gpt_5_6_family_uses_responses_api() {
    assert!(copilot_model_uses_responses_api("gpt-5.6-terra"));
    assert!(copilot_model_uses_responses_api("gpt-5.6-sol"));
    assert!(copilot_model_uses_responses_api("gpt-5.6-luna"));
    assert!(!copilot_model_uses_responses_api("gpt-5.4"));
    assert!(!copilot_model_uses_responses_api("claude-sonnet-4.6"));
    assert_eq!(copilot_api_path(true), "responses");
    assert_eq!(copilot_api_path(false), "chat/completions");
}

#[test]
fn should_route_response_only_catalog_model_to_responses() {
    let catalog = std::collections::HashMap::from([(
        "gpt-6.1-sol".to_string(),
        vec!["/responses".to_string()],
    )]);

    assert!(copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "gpt-6.1-sol"
    ));
}

#[test]
fn should_route_chat_only_catalog_model_to_chat_despite_name_fallback() {
    let catalog = std::collections::HashMap::from([(
        "gpt-5.6-sol".to_string(),
        vec!["/chat/completions".to_string()],
    )]);

    assert!(!copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "gpt-5.6-sol"
    ));
}

#[test]
fn should_keep_legacy_routing_when_both_endpoints_are_advertised() {
    let catalog = std::collections::HashMap::from([(
        "gpt-5.6-sol".to_string(),
        vec!["/responses".to_string(), "/chat/completions".to_string()],
    )]);

    assert!(copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "gpt-5.6-sol"
    ));
}

#[test]
fn should_keep_legacy_routing_when_endpoint_metadata_is_empty() {
    let catalog = std::collections::HashMap::from([("gpt-5.6-sol".to_string(), Vec::new())]);

    assert!(copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "gpt-5.6-sol"
    ));
}

#[test]
fn should_keep_claude_on_chat_when_catalog_is_unavailable() {
    let catalog = std::collections::HashMap::new();

    assert!(!copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "claude-sonnet-5.5"
    ));
}

#[test]
fn should_accept_advertised_endpoint_without_leading_slash() {
    let catalog = std::collections::HashMap::from([(
        "gpt-6.1-sol".to_string(),
        vec!["responses".to_string()],
    )]);

    assert!(copilot_model_uses_responses_api_with_catalog(
        &catalog,
        "gpt-6.1-sol"
    ));
}

#[test]
fn should_use_provider_catalog_for_modern_model_routing() {
    let provider = make_test_provider(Vec::new());
    provider
        .model_endpoints
        .write()
        .unwrap()
        .insert("gpt-6.1-sol".to_string(), vec!["/responses".to_string()]);

    assert!(provider.uses_responses_api("gpt-6.1-sol"));
}

#[test]
fn context_window_handles_dot_and_dash_names() {
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "claude-opus-4.6",
            Some("copilot")
        ),
        Some(200_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "claude-opus-4-6",
            Some("copilot")
        ),
        Some(200_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "claude-opus-4.6-fast",
            Some("copilot")
        ),
        Some(200_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "claude-sonnet-4.6",
            Some("copilot")
        ),
        Some(128_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "claude-sonnet-4-6",
            Some("copilot")
        ),
        Some(128_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider("gpt-5.4", Some("copilot")),
        Some(128_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider("gpt-5.4-pro", Some("copilot")),
        Some(128_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "gpt-5.3-codex",
            Some("copilot")
        ),
        Some(128_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "gemini-3-pro-preview",
            Some("copilot")
        ),
        Some(1_000_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "gemini-2.5-pro",
            Some("copilot")
        ),
        Some(1_000_000)
    );
    assert_eq!(
        jcode_base::provider::context_limit_for_model_with_provider(
            "unknown-model",
            Some("copilot")
        ),
        Some(128_000)
    );
}
