// Purpose: Compare both endpoint payloads and fingerprint inputs with the original builders.
// Invariants: Use synthetic requests and preserve discovered output limits and parallel-tool capability flags.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_metadata.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openai/src/request/tools.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Tests for the canonical Copilot request payload and its fingerprint.
//! Pure payload tests; no network.

use super::*;
use jcode_provider_core::fingerprint::stable_hash_json;

fn provider() -> CopilotApiProvider {
    CopilotApiProvider {
        client: jcode_provider_core::shared_http_client(),
        endpoints: copilot_auth::CopilotEndpoints::from_enterprise_url(None).unwrap(),
        model: Arc::new(RwLock::new(DEFAULT_MODEL.to_string())),
        model_selected: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        github_token: "test-token".into(),
        bearer_token: Arc::new(tokio::sync::RwLock::new(None)),
        fetched_models: Arc::new(RwLock::new(Vec::new())),
        catalog_source: Arc::new(RwLock::new(CatalogSource::None)),
        session_id: "test-session".into(),
        machine_id: "test-machine".into(),
        init_ready: Arc::new(tokio::sync::Notify::new()),
        init_done: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        premium_mode: Arc::new(std::sync::atomic::AtomicU8::new(0)),
        user_turn_count: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        reasoning_effort: Arc::new(RwLock::new(None)),
        model_efforts: Arc::new(RwLock::new(Default::default())),
        model_endpoints: Arc::new(RwLock::new(Default::default())),
        model_metadata: Arc::new(RwLock::new(Default::default())),
        created_at: std::time::Instant::now(),
    }
}

// Deliberately retain the legacy owned construction as an independent oracle.
fn legacy(
    provider: &CopilotApiProvider,
    model: &str,
    responses: bool,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    system: &str,
) -> (Value, Vec<Value>, Option<Value>, Option<Value>, usize) {
    let (payload, input, system, tools) = if responses {
        let mut input = jcode_provider_openai::build_responses_input(messages);
        jcode_provider_openai::downgrade_web_search_calls(&mut input);
        let tools = jcode_provider_openai::build_tools(tools);
        let mut payload = json!({
            "model": model, "input": &input, "stream": true,
            "max_output_tokens": 32_768u32,
        });
        if !system.is_empty() {
            payload["instructions"] = json!(system);
        }
        provider.add_reasoning_effort_parameter(&mut payload, model, true);
        if !tools.is_empty() {
            payload["tools"] = json!(&tools);
        }
        (
            payload,
            input,
            (!system.is_empty()).then(|| json!(system)),
            tools,
        )
    } else {
        let input = CopilotApiProvider::build_messages(system, messages);
        let tools = CopilotApiProvider::build_tools(tools);
        let mut payload = json!({"model": model, "messages": &input, "stream": true});
        CopilotApiProvider::add_max_token_parameter(&mut payload, model, 32_768u32);
        provider.add_reasoning_effort_parameter(&mut payload, model, false);
        if !tools.is_empty() {
            payload["tools"] = json!(&tools);
        }
        let system = input
            .first()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
            .cloned();
        (payload, input, system, tools)
    };
    let count = tools.len();
    let tools = (!tools.is_empty()).then(|| Value::Array(tools.clone()));
    (payload, input, system, tools, count)
}

fn assert_legacy_equivalence(model: &str, responses: bool) {
    assert_eq!(copilot_model_uses_responses_api(model), responses);
    let provider = provider();
    provider
        .model_efforts
        .write()
        .unwrap()
        .insert(model.into(), vec!["high".into()]);
    let messages = [ChatMessage {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "Hello 世界\n\"quoted\"".into(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let populated_tools = [ToolDefinition::new(
        "lookup",
        "Lookup 世界",
        json!({"type": "object", "properties": {"query": {"type": "string"}}, "additionalProperties": false}),
    )];
    for system in ["", "System 世界\n\"quoted\""] {
        for tools in [&[][..], &populated_tools[..]] {
            for effort in [None, Some("high".to_string())] {
                *provider.reasoning_effort.write().unwrap() = effort;
                let (expected_payload, expected_input, expected_system, expected_tools, count) =
                    legacy(&provider, model, responses, &messages, tools, system);
                let payload =
                    provider.canonical_payload(model, responses, &messages, tools, system);
                let (input, diagnostic_system, diagnostic_tools) =
                    canonical_diagnostic_parts(&payload, responses);
                assert_eq!(payload, expected_payload);
                assert_eq!(
                    serde_json::to_vec(&payload).unwrap(),
                    serde_json::to_vec(&expected_payload).unwrap()
                );
                assert_eq!(input, expected_input);
                assert_eq!(diagnostic_system, expected_system.as_ref());
                assert_eq!(diagnostic_tools, expected_tools.as_ref());
                assert_eq!(
                    Some(
                        diagnostic_tools
                            .and_then(Value::as_array)
                            .map_or(0, Vec::len)
                    ),
                    Some(count)
                );
                assert_eq!(
                    stable_hash_json(&payload),
                    stable_hash_json(&expected_payload)
                );
                assert_eq!(stable_hash_json(input), stable_hash_json(&expected_input));
                for (actual, expected) in [
                    (diagnostic_system, expected_system.as_ref()),
                    (diagnostic_tools, expected_tools.as_ref()),
                ] {
                    assert_eq!(actual.map(stable_hash_json), expected.map(stable_hash_json));
                    assert_eq!(
                        actual.map(|v| serde_json::to_vec(v).unwrap().len()),
                        expected.map(|v| serde_json::to_vec(v).unwrap().len())
                    );
                }
                let items = payload[if responses { "input" } else { "messages" }]
                    .as_array()
                    .unwrap();
                assert!(std::ptr::eq(input.as_ptr(), items.as_ptr()));
                if let Some(system_value) = diagnostic_system {
                    assert!(std::ptr::eq(
                        system_value,
                        if responses {
                            &payload["instructions"]
                        } else {
                            &items[0]
                        }
                    ));
                    assert_eq!(system_value.is_string(), responses);
                } else {
                    assert!(system.is_empty());
                }
                if let Some(tools_value) = diagnostic_tools {
                    assert!(std::ptr::eq(tools_value, &payload["tools"]));
                } else {
                    assert!(payload.get("tools").is_none());
                    assert_eq!(count, 0);
                }
            }
        }
    }
}

#[test]
fn responses_canonical_payload_matches_legacy() {
    assert_legacy_equivalence("gpt-5.6", true);
}

#[test]
fn chat_canonical_payload_matches_legacy() {
    assert_legacy_equivalence("gpt-4o", false);
}

#[test]
fn canonical_payload_preserves_discovered_model_limits_and_tool_capabilities() {
    let provider = provider();
    let model = "future-copilot-model-2099";
    let models: Vec<copilot_auth::CopilotModelInfo> = serde_json::from_value(json!([{
        "id": model,
        "supported_endpoints": ["/responses"],
        "capabilities": {
            "limits": {"max_output_tokens": 65536},
            "supports": {"parallel_tool_calls": false}
        }
    }]))
    .unwrap();
    provider.install_model_metadata(
        models
            .iter()
            .map(|model| (model.id.clone(), model.metadata()))
            .collect(),
    );
    assert!(provider.uses_responses_api(model));
    let tools = [ToolDefinition::new(
        "lookup",
        "Look up a value",
        json!({"type": "object"}),
    )];
    for responses in [false, true] {
        let payload = provider.canonical_payload(model, responses, &[], &tools, "system");
        assert_eq!(
            payload[if responses {
                "max_output_tokens"
            } else {
                "max_tokens"
            }],
            65536
        );
        assert_eq!(payload["parallel_tool_calls"], false);
        let (input, _, diagnostic_tools) = canonical_diagnostic_parts(&payload, responses);
        assert_eq!(
            input,
            payload[if responses { "input" } else { "messages" }]
                .as_array()
                .unwrap()
        );
        assert!(std::ptr::eq(diagnostic_tools.unwrap(), &payload["tools"]));
    }
}
