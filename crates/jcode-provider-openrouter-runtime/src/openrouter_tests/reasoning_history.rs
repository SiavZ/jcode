// Purpose: Inspect captured follow-up turns after interrupted thinking and tool calls.
// Invariants: Avoid empty assistant messages and replay reasoning only where the provider supports it.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_history.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Regression for issue #321: when an assistant turn is interrupted mid-thinking
/// on a direct OpenAI-compatible provider that does not support reasoning replay
/// (e.g. DeepSeek), the persisted assistant message contains only a `Reasoning`
/// block. The request builder must not emit an assistant message that has
/// neither `content` nor `tool_calls`, otherwise the provider rejects the whole
/// request with 400 "Invalid assistant message: content or tool_calls must be
/// set" and the session can never recover.
#[test]
fn interrupted_reasoning_only_assistant_message_is_not_sent_empty() {
    let _lock = ENV_LOCK.lock();
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        profile_id: Some("deepseek".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "do a thing".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        // Assistant turn that was interrupted while only reasoning had streamed,
        // so it carries a Reasoning block but no text or tool calls.
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Reasoning {
                text: "thinking about the request".to_string(),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "actually do this instead".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut stream = provider
            .complete(&messages, &[], "", None)
            .await
            .expect("fake chat request should start");
        while let Some(event) = stream.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    let body = parse_captured_request_body(&request);
    let api_messages = body
        .get("messages")
        .and_then(|m| m.as_array())
        .expect("request should contain messages array");

    for msg in api_messages {
        if msg.get("role").and_then(|v| v.as_str()) != Some("assistant") {
            continue;
        }
        let has_content = msg
            .get("content")
            .map(|v| !v.is_null() && v.as_str().map(|s| !s.is_empty()).unwrap_or(true))
            .unwrap_or(false);
        let has_tool_calls = msg
            .get("tool_calls")
            .and_then(|v| v.as_array())
            .map(|calls| !calls.is_empty())
            .unwrap_or(false);
        assert!(
            has_content || has_tool_calls,
            "assistant message must carry content or tool_calls (issue #321); got: {msg}"
        );
    }
}

/// Companion to issue #321: when the provider *does* support reasoning replay
/// (e.g. a generic OpenRouter-style endpoint with provider features enabled and
/// thinking on), an interrupted reasoning-only assistant turn should be sent
/// with both a `reasoning_content` field and a valid (empty) `content`, so the
/// turn is preserved without violating the "content or tool_calls" requirement.
#[test]
fn interrupted_reasoning_only_assistant_message_keeps_reasoning_with_content() {
    let _lock = ENV_LOCK.lock();
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        profile_id: None,
        supports_provider_features: true,
        supports_model_catalog: false,
        ..make_custom_compatible_provider()
    };

    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "do a thing".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Reasoning {
                text: "thinking about the request".to_string(),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "actually do this instead".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut stream = provider
            .complete(&messages, &[], "", None)
            .await
            .expect("fake chat request should start");
        while let Some(event) = stream.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    let body = parse_captured_request_body(&request);
    let api_messages = body
        .get("messages")
        .and_then(|m| m.as_array())
        .expect("request should contain messages array");

    let assistant = api_messages
        .iter()
        .find(|msg| msg.get("role").and_then(|v| v.as_str()) == Some("assistant"))
        .expect("request should retain the interrupted assistant turn");

    assert!(
        assistant.get("reasoning_content").is_some(),
        "reasoning-capable provider should keep reasoning_content; got: {assistant}"
    );
    assert!(
        assistant.get("content").is_some(),
        "interrupted reasoning-only assistant turn must still carry content (issue #321); got: {assistant}"
    );
}

/// Regression for issue #322: the dedicated Kimi coding endpoint
/// (`https://api.kimi.com/coding/v1`, model `kimi-for-coding`) enables thinking
/// server-side and rejects any assistant tool-call message that lacks
/// `reasoning_content` with 400 "thinking is enabled but reasoning_content is
/// missing in assistant tool call message". When an assistant turn produced a
/// tool call without an accompanying reasoning block (the common case once the
/// thinking stream is not persisted), the request builder must still attach a
/// `reasoning_content` field to that assistant message so the endpoint accepts
/// the request.
#[test]
fn kimi_for_coding_tool_call_message_includes_reasoning_content() {
    let _lock = ENV_LOCK.lock();
    let _thinking = EnvVarGuard::remove("JCODE_OPENROUTER_THINKING");
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        // The dedicated Kimi coding endpoint is a direct OpenAI-compatible
        // profile (no OpenRouter provider routing features).
        profile_id: Some("kimi".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        model: Arc::new(RwLock::new("kimi-for-coding".to_string())),
        ..make_custom_compatible_provider()
    };

    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "list the files".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        // Assistant turn that emitted a tool call but whose hidden reasoning was
        // not persisted (so there is no Reasoning block to replay).
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "ls"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "call_1".to_string(),
                content: "a.txt\nb.txt".to_string(),
                is_error: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut stream = provider
            .complete(&messages, &[], "", None)
            .await
            .expect("fake chat request should start");
        while let Some(event) = stream.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    let body = parse_captured_request_body(&request);
    let api_messages = body
        .get("messages")
        .and_then(|m| m.as_array())
        .expect("request should contain messages array");

    let assistant = api_messages
        .iter()
        .find(|msg| {
            msg.get("role").and_then(|v| v.as_str()) == Some("assistant")
                && msg.get("tool_calls").is_some()
        })
        .expect("request should retain the assistant tool-call turn");

    let reasoning = assistant.get("reasoning_content");
    assert!(
        reasoning.is_some_and(|value| value.as_str().is_some_and(|s| !s.is_empty())),
        "Kimi coding endpoint requires reasoning_content on assistant tool-call messages (issue #322); got: {assistant}"
    );
}

/// Regression for issue #815: DeepSeek-family models on direct
/// OpenAI-compatible profiles require the reasoning returned alongside an
/// assistant tool call to be replayed on the next request. These routes do not
/// enable OpenRouter provider features, so model-family detection must unlock
/// the stored `reasoning_content` without adding a top-level thinking config.
#[test]
fn direct_compatible_deepseek_tool_call_replays_reasoning_content() {
    let _lock = ENV_LOCK.lock();
    let _thinking = EnvVarGuard::remove("JCODE_OPENROUTER_THINKING");
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        profile_id: Some("opencode-zen".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        model: Arc::new(RwLock::new("deepseek-v4-flash-free".to_string())),
        ..make_custom_compatible_provider()
    };

    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "list the files".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Reasoning {
                    text: "I should inspect the workspace first.".to_string(),
                },
                ContentBlock::ToolUse {
                    id: "call_1".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({"command": "ls"}),
                    thought_signature: None,
                },
            ]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "call_1".to_string(),
                content: "a.txt\nb.txt".to_string(),
                is_error: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut stream = provider
            .complete(&messages, &[], "", None)
            .await
            .expect("fake chat request should start");
        while let Some(event) = stream.next().await {
            if event.is_err() {
                break;
            }
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    let body = parse_captured_request_body(&request);
    let assistant = body["messages"]
        .as_array()
        .expect("request should contain messages array")
        .iter()
        .find(|message| {
            message.get("role").and_then(|value| value.as_str()) == Some("assistant")
                && message.get("tool_calls").is_some()
        })
        .expect("request should retain the assistant tool-call turn");

    assert_eq!(
        assistant
            .get("reasoning_content")
            .and_then(|value| value.as_str()),
        Some("I should inspect the workspace first."),
        "direct DeepSeek request must replay stored reasoning_content (issue #815): {assistant}"
    );
    assert!(
        body.get("thinking").is_none(),
        "server-managed thinking must not add OpenRouter's top-level thinking field: {body}"
    );
}
