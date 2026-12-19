// Purpose: Check built-in Azure Responses, named Azure chat, deployment switches and HTTP errors.
// Invariants: Only the built-in route changes protocol and errors identify the actual deployment and path.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openai_compatible_runtime.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_construction.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn azure_tool_turn_uses_responses_with_reasoning_and_replays_tool_history() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (requests_tx, requests_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for turn in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buf[..n]);
                if let Some(headers_end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                    let headers =
                        String::from_utf8_lossy(&bytes[..headers_end]).to_ascii_lowercase();
                    let length: usize = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .unwrap()
                        .parse()
                        .unwrap();
                    if bytes.len() >= headers_end + 4 + length {
                        break;
                    }
                }
            }
            requests_tx.send(String::from_utf8(bytes).unwrap()).unwrap();
            let body = if turn == 0 {
                "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"rs_1\",\"type\":\"reasoning\",\"summary\":[],\"encrypted_content\":\"encrypted-reasoning\"}}\n\ndata: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"bash\",\"arguments\":\"\"}}\n\ndata: {\"type\":\"response.function_call_arguments.done\",\"item_id\":\"fc_1\",\"arguments\":\"{\\\"cmd\\\":\\\"pwd\\\"}\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
            } else {
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"done\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{}}\n\n"
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    let provider = OpenRouterProvider {
        api_base: format!("http://{addr}/openai/v1"),
        profile_id: Some("azure-openai".into()),
        builtin_azure: true,
        auth: Arc::new(|| {
            Ok(ProviderAuth::HeaderValue {
                header_name: reqwest::header::HeaderName::from_static("api-key"),
                value: "test-key".into(),
                label: "test".into(),
            })
        }),
        ..make_custom_compatible_provider()
    };
    provider.set_model("southindia-production").unwrap();
    provider.set_reasoning_effort("high").unwrap();
    let tools = vec![ToolDefinition {
        name: "bash".into(),
        description: "run".into(),
        input_schema: serde_json::json!({"type":"object","properties":{"cmd":{"type":"string"}}}),
        defer_loading: false,
    }];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut first = provider
            .complete(&[Message::user("run pwd")], &tools, "sys", None)
            .await
            .unwrap();
        let mut called = false;
        let mut reasoning = None;
        while let Some(event) = first.next().await {
            match event.unwrap() {
                StreamEvent::ToolUseStart { .. } => called = true,
                StreamEvent::OpenAIReasoning {
                    id,
                    summary,
                    encrypted_content,
                    status,
                } => {
                    reasoning = Some(ContentBlock::OpenAIReasoning {
                        id,
                        summary,
                        encrypted_content,
                        status,
                    });
                }
                _ => {}
            }
        }
        assert!(called, "Responses function call must reach the agent");
        let mut assistant = Message::assistant_text("");
        assistant.content = vec![
            reasoning.expect("encrypted reasoning item must reach the agent"),
            ContentBlock::ToolUse {
                id: "call_1".into(),
                name: "bash".into(),
                input: serde_json::json!({"cmd":"pwd"}),
                thought_signature: None,
            },
        ]
        .into();
        let history = [
            Message::user("run pwd"),
            assistant,
            Message::tool_result("call_1", "/repo", false),
        ];
        let mut second = provider
            .complete(&history, &tools, "sys", None)
            .await
            .unwrap();
        let mut text = false;
        while let Some(event) = second.next().await {
            if matches!(event.unwrap(), StreamEvent::TextDelta(_)) {
                text = true;
            }
        }
        assert!(text, "Responses text must reach the agent");
    });
    let requests = [
        requests_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        requests_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
    ];
    for raw in &requests {
        assert!(raw.starts_with("POST /openai/v1/responses "), "{raw}");
        assert!(
            raw.to_ascii_lowercase().contains("api-key: test-key"),
            "{raw}"
        );
        let body: serde_json::Value =
            serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["model"], "southindia-production");
        assert_eq!(body["reasoning"]["effort"], "high");
        assert_eq!(body["tools"][0]["name"], "bash");
        assert_eq!(body["input"][0]["role"], "user");
        assert_eq!(body["store"], false);
    }
    let followup: serde_json::Value =
        serde_json::from_str(requests[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(
        followup["input"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["type"] == "function_call" && item["call_id"] == "call_1")
    );
    assert!(
        followup["input"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["type"] == "function_call_output" && item["call_id"] == "call_1")
    );
    assert!(
        followup["input"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["type"] == "reasoning"
                && item["encrypted_content"] == "encrypted-reasoning")
    );
}

#[test]
fn azure_runtime_constructor_preserves_azure_route_identity() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "azure-openai");
    let _base = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_BASE",
        "https://example.services.ai.azure.com/openai/v1",
    );
    let _features = EnvVarGuard::set("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    let _catalog = EnvVarGuard::set("JCODE_OPENROUTER_MODEL_CATALOG", "0");
    let _auth = EnvVarGuard::set("JCODE_OPENROUTER_AUTH_HEADER", "api-key");
    let _key_name = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_KEY_NAME",
        jcode_base::auth::azure::API_KEY_ENV,
    );
    let _env_file = EnvVarGuard::set(
        "JCODE_OPENROUTER_ENV_FILE",
        jcode_base::auth::azure::ENV_FILE,
    );
    let _key = EnvVarGuard::set(jcode_base::auth::azure::API_KEY_ENV, "test-key");
    let _model = EnvVarGuard::set("JCODE_OPENROUTER_MODEL", "southindia-production");
    let _azure_effort = EnvVarGuard::set("AZURE_OPENAI_REASONING_EFFORT", "high");
    let provider = OpenRouterProvider::new().unwrap();
    assert_eq!(provider.profile_id.as_deref(), Some("azure-openai"));
    assert!(!provider.is_user_named_profile());
    let (label, api_method, _) = provider.direct_openai_compatible_route_parts().unwrap();
    assert_eq!(provider.runtime_display_name(), "Azure OpenAI");
    assert_eq!(label, "Azure OpenAI");
    assert_eq!(api_method, "openrouter");
    assert!(provider.supports_openai_reasoning_effort());
    assert_eq!(provider.reasoning_effort().as_deref(), Some("high"));
    assert_eq!(provider.model(), "southindia-production");
    provider.set_model("another-deployment").unwrap();
    assert_eq!(provider.reasoning_effort().as_deref(), Some("high"));
    let fork = provider.fork();
    assert_eq!(fork.runtime_display_name(), "Azure OpenAI");
    assert!(
        fork.model_routes()
            .iter()
            .any(|route| route.api_method == "openrouter")
    );
}

#[test]
fn named_azure_openai_profile_keeps_chat_protocol_and_named_route() {
    let _lock = ENV_LOCK.lock();
    let _namespace = EnvVarGuard::remove("JCODE_OPENROUTER_CACHE_NAMESPACE");
    let (api_base, captured) = spawn_single_response_chat_server();
    let profile = jcode_base::config::NamedProviderConfig {
        base_url: api_base,
        api_key: Some("test-key".into()),
        default_model: Some("custom-chat-deployment".into()),
        ..Default::default()
    };
    let provider =
        OpenRouterProvider::new_named_openai_compatible("azure-openai", &profile).unwrap();
    assert!(provider.is_user_named_profile());
    assert_eq!(provider.runtime_display_name(), "azure-openai");
    let (label, method, _) = provider.direct_openai_compatible_route_parts().unwrap();
    assert_eq!(label, "azure-openai");
    assert_eq!(method, "openai-compatible:azure-openai");
    assert!(!provider.supports_openai_reasoning_effort());
    let fork = provider.fork();
    assert_eq!(fork.runtime_display_name(), "azure-openai");
    assert!(
        fork.model_routes()
            .iter()
            .any(|route| route.api_method == "openai-compatible:azure-openai")
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut stream = fork
            .complete(&[Message::user("hello")], &[], "test", None)
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
    });
    let raw = captured.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(raw.starts_with("POST /v1/chat/completions "), "{raw}");
    let body: serde_json::Value =
        serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["model"], "custom-chat-deployment");
    assert!(body.get("messages").is_some());
    assert!(body.get("input").is_none());
}

#[test]
fn builtin_azure_does_not_send_global_reasoning_default_to_unknown_deployment() {
    let _lock = ENV_LOCK.lock();
    let home = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().to_str().unwrap());
    let (api_base, captured) = spawn_single_response_chat_server();
    let _namespace = EnvVarGuard::set("JCODE_OPENROUTER_CACHE_NAMESPACE", "azure-openai");
    let _base = EnvVarGuard::set("JCODE_OPENROUTER_API_BASE", api_base);
    let _features = EnvVarGuard::set("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    let _catalog = EnvVarGuard::set("JCODE_OPENROUTER_MODEL_CATALOG", "0");
    let _key_name = EnvVarGuard::set(
        "JCODE_OPENROUTER_API_KEY_NAME",
        jcode_base::auth::azure::API_KEY_ENV,
    );
    let _env_file = EnvVarGuard::set(
        "JCODE_OPENROUTER_ENV_FILE",
        jcode_base::auth::azure::ENV_FILE,
    );
    let _key = EnvVarGuard::set(jcode_base::auth::azure::API_KEY_ENV, "test-key");
    let _model = EnvVarGuard::set("JCODE_OPENROUTER_MODEL", "nonreasoning-deployment");
    let _azure_effort = EnvVarGuard::remove("AZURE_OPENAI_REASONING_EFFORT");
    let provider = OpenRouterProvider::new().unwrap();
    provider.set_model("nonreasoning-deployment").unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut stream = provider
            .complete(&[Message::user("hello")], &[], "test", None)
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
    });
    let raw = captured.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(raw.starts_with("POST /v1/responses "), "{raw}");
    let body: serde_json::Value =
        serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["model"], "nonreasoning-deployment");
    assert!(
        body.get("reasoning").is_none(),
        "unexpected reasoning default: {body}"
    );
}

#[test]
fn azure_responses_http_error_names_the_actual_route() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf);
        let body = r#"{"error":{"message":"deployment missing"}}"#;
        let response = format!(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let provider = OpenRouterProvider {
        api_base: format!("http://{addr}/openai/v1"),
        profile_id: Some("azure-openai".into()),
        builtin_azure: true,
        ..make_custom_compatible_provider()
    };
    provider.set_model("custom-deployment").unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let error = rt.block_on(async {
        let mut stream = provider
            .complete(&[Message::user("test")], &[], "", None)
            .await
            .unwrap();
        loop {
            match stream.next().await {
                Some(Err(error)) => break error,
                Some(Ok(_)) => continue,
                None => panic!("HTTP 400 must reach the caller"),
            }
        }
    });
    let error = error.to_string();
    assert!(
        error.contains("Azure OpenAI Responses request failed"),
        "{error}"
    );
    assert!(error.contains("/openai/v1/responses"), "{error}");
    assert!(error.contains("custom-deployment"), "{error}");
}
