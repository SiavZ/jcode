// Purpose: Inspect unified and direct effort fields and retain the opt-in live smoke test.
// Invariants: Normal tests capture loopback requests and the credentialed smoke test stays ignored.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/profile_config.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn openrouter_chat_request_sends_unified_reasoning_effort() {
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        model: Arc::new(RwLock::new("anthropic/claude-sonnet-4.6".to_string())),
        supports_model_catalog: false,
        ..make_provider()
    };
    provider
        .set_reasoning_effort("high")
        .expect("OpenRouter unified reasoning should accept high effort");

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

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
            event.expect("stream event should parse");
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    assert!(
        request.contains(r#""reasoning":{"effort":"high"}"#),
        "OpenRouter request should include unified reasoning effort: {request}"
    );
    assert!(
        !request.contains(r#""thinking":{"type":"enabled"}"#),
        "unified reasoning should supersede legacy thinking override: {request}"
    );
}

fn live_openrouter_models() -> Vec<String> {
    jcode_env::var("JCODE_LIVE_OPENROUTER_MODELS")
        .or_else(|_| jcode_env::var("JCODE_OPENROUTER_MODEL"))
        .unwrap_or_else(|_| "anthropic/claude-sonnet-4.6".to_string())
        .split([',', '\n'])
        .map(str::trim)
        .filter(|model| !model.is_empty())
        .map(ToString::to_string)
        .collect()
}

async fn collect_openrouter_live_smoke_stream(
    mut stream: EventStream,
    timeout: Duration,
) -> Result<(usize, usize, bool)> {
    tokio::time::timeout(timeout, async move {
        let mut text_bytes = 0usize;
        let mut thinking_bytes = 0usize;
        let mut saw_message_end = false;
        while let Some(event) = stream.next().await {
            match event? {
                StreamEvent::TextDelta(text) => {
                    text_bytes += text.len();
                }
                StreamEvent::ThinkingDelta(text) => {
                    thinking_bytes += text.len();
                }
                StreamEvent::MessageEnd { .. } => {
                    saw_message_end = true;
                    break;
                }
                StreamEvent::Error { message, .. } => anyhow::bail!(message),
                _ => {}
            }
        }
        Ok((text_bytes, thinking_bytes, saw_message_end))
    })
    .await
    .context("live OpenRouter smoke timed out")?
}

#[tokio::test]
#[ignore = "live smoke: requires OPENROUTER_API_KEY or configured OpenRouter credentials"]
async fn live_openrouter_unified_reasoning_smoke() -> Result<()> {
    let _env_lock = ENV_LOCK.lock();
    let Some(token) = OpenRouterProvider::get_api_key() else {
        eprintln!(
            "skipping live OpenRouter smoke: OPENROUTER_API_KEY or configured OpenRouter credentials not found"
        );
        return Ok(());
    };

    let models = live_openrouter_models();
    let effort = jcode_env::var("JCODE_LIVE_OPENROUTER_REASONING_EFFORT")
        .unwrap_or_else(|_| "low".to_string());
    let max_tokens = jcode_env::var("JCODE_LIVE_OPENROUTER_MAX_TOKENS")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(1024);

    for model in models {
        let token = token.clone();
        let provider = OpenRouterProvider {
            auth: Arc::new(move || {
                Ok(ProviderAuth::AuthorizationBearer {
                    token: token.clone(),
                    label: configured_api_key_name(),
                })
            }),
            model: Arc::new(RwLock::new(model.clone())),
            max_tokens: Some(max_tokens),
            ..make_provider()
        };
        provider.set_reasoning_effort(&effort)?;

        let messages = vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "Live smoke test: answer exactly OK.".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        }];

        let stream = provider
            .complete(
                &messages,
                &[],
                "You are a live provider smoke test. Keep the answer tiny.",
                None,
            )
            .await
            .with_context(|| format!("starting live OpenRouter stream for {model}"))?;
        let (text_bytes, thinking_bytes, saw_message_end) =
            collect_openrouter_live_smoke_stream(stream, Duration::from_secs(90))
                .await
                .with_context(|| format!("collecting live OpenRouter stream for {model}"))?;

        eprintln!(
            "live OpenRouter reasoning smoke passed: model={model}, effort={effort}, text_bytes={text_bytes}, thinking_bytes={thinking_bytes}, message_end={saw_message_end}"
        );
        assert!(
            text_bytes > 0 || thinking_bytes > 0,
            "live OpenRouter response for {model} contained neither text nor thinking deltas"
        );
    }

    Ok(())
}

#[test]
fn direct_deepseek_chat_request_sends_reasoning_effort() {
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        model: Arc::new(RwLock::new("deepseek-v4-pro".to_string())),
        profile_id: Some("deepseek".to_string()),
        supports_provider_features: false,
        supports_model_catalog: false,
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };
    provider
        .set_reasoning_effort("max")
        .expect("DeepSeek direct profile should accept max effort");

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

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
            event.expect("stream event should parse");
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    assert!(
        request.starts_with("POST /v1/chat/completions "),
        "unexpected chat request: {request}"
    );
    assert!(
        request.contains(r#""model":"deepseek-v4-pro""#),
        "request should contain model: {request}"
    );
    assert!(
        request.contains(r#""reasoning_effort":"max""#),
        "DeepSeek request should include max reasoning effort: {request}"
    );
}

#[test]
fn sol_compatible_request_sends_low_reasoning_effort() {
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        model: Arc::new(RwLock::new("gpt-6.1-sol".to_string())),
        supports_provider_features: false,
        supports_model_catalog: false,
        send_openrouter_headers: false,
        ..make_custom_compatible_provider()
    };
    provider
        .set_reasoning_effort("low")
        .expect("Sol supports low effort");
    assert_eq!(provider.reasoning_effort().as_deref(), Some("low"));
    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut stream = provider.complete(&messages, &[], "", None).await.unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
    });
    let request = request_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(request.contains(r#""model":"gpt-6.1-sol""#), "{request}");
    assert!(request.contains(r#""reasoning_effort":"low""#), "{request}");

    let disabled = OpenRouterProvider {
        reasoning_effort_support: Some(false),
        ..make_custom_compatible_provider()
    };
    disabled.set_model("gpt-6.1-sol").unwrap();
    assert!(disabled.set_reasoning_effort("low").is_err());
    for unknown in ["gpt-6", "gpt-6.1-sol-pro", "gpt-7"] {
        assert!(!OpenRouterProvider::model_is_openai_reasoning_family(
            unknown
        ));
    }
}

#[test]
fn direct_openai_compatible_chat_request_preserves_max_reasoning_effort() {
    let (api_base, request_rx) = spawn_single_response_chat_server();
    let provider = OpenRouterProvider {
        api_base,
        model: Arc::new(RwLock::new("gpt-5.5".to_string())),
        supports_provider_features: false,
        supports_model_catalog: false,
        send_openrouter_headers: false,
        conversation_id: new_conversation_id(),
        ..make_custom_compatible_provider()
    };
    provider
        .set_reasoning_effort("max")
        .expect("direct OpenAI-compatible profile should accept max effort");

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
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
            event.expect("stream event should parse");
        }
    });

    let request = request_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("capture fake provider request");
    assert!(
        request.contains(r#""reasoning_effort":"max""#),
        "direct compatible request must preserve OpenAI max: {request}"
    );
}
