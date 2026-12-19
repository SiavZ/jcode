// Purpose: Check normalization logs, strict tool schemas, native replay, oversized compaction and deferred tools.
// Invariants: Compare serialized input and diagnostic counts and insert only referenced available definitions.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/request/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openai/src/request/outputs.rs
// ├── crates/jcode-provider-openai/src/request/tools.rs
// └── external: serde_json [test]
use super::*;
use jcode_message_types::ToolDefinition;
use serde_json::json;

fn tool_call(id: &str) -> ChatMessage {
    ChatMessage {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: id.into(),
            name: "read".into(),
            input: json!({}),
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

#[test]
fn relocated_outputs_are_not_logged_as_duplicates() {
    for messages in [
        vec![tool_call("a"), ChatMessage::tool_result("a", "real", false)],
        vec![tool_call("a")],
        vec![ChatMessage::tool_result("a", "real", false), tool_call("a")],
        vec![
            tool_call("a"),
            tool_call("b"),
            ChatMessage::tool_result("b", "second", false),
            ChatMessage::tool_result("a", "first", false),
        ],
    ] {
        let mut logs = Vec::new();
        let items = build_responses_input_with_logger(&messages, |_, message| {
            logs.push(message.to_string());
        });
        assert!(
            !logs.iter().any(|log| log.contains("duplicate tool output")),
            "{logs:?}"
        );
        let calls = messages
            .iter()
            .filter(|msg| msg.role == Role::Assistant)
            .count();
        assert_eq!(items.len(), calls * 2);
        for pair in items.as_chunks::<2>().0 {
            assert_eq!(pair[0]["type"], "function_call");
            assert_eq!(pair[1]["type"], "function_call_output");
            assert_eq!(pair[0]["call_id"], pair[1]["call_id"]);
        }
    }
}

#[test]
fn actual_duplicate_outputs_still_log_and_preserve_selected_output() {
    // Distinct persisted IDs can collide after OpenAI ID sanitization.
    let messages = vec![
        tool_call("a.b"),
        ChatMessage::tool_result("a.b", "first", false),
        tool_call("a_b"),
        ChatMessage::tool_result("a_b", "second", false),
    ];
    let mut logs = Vec::new();
    let items = build_responses_input_with_logger(&messages, |_, message| {
        logs.push(message.to_string());
    });
    assert!(
        logs.iter()
            .any(|log| log == "[openai] Dropped 1 duplicate tool output(s) during re-ordering"),
        "{logs:?}"
    );
    assert_eq!(
        items,
        vec![
            json!({"type":"function_call", "name":"read", "arguments":"{}", "call_id":"a_b"}),
            json!({"type":"function_call_output", "call_id":"a_b", "output":"first"}),
            json!({"type":"function_call", "name":"read", "arguments":"{}", "call_id":"a_b"}),
            json!({"type":"function_call_output", "call_id":"a_b", "output":"first"}),
        ]
    );
}

#[test]
fn build_tools_flattens_allof_schema_for_openai() {
    let defs = vec![ToolDefinition {
        name: "read".to_string(),
        description: "Read params".to_string(),
        input_schema: json!({
            "allOf": [
                {
                    "type": "object",
                    "properties": {
                        "file_path": { "type": "string" }
                    },
                    "required": ["file_path"]
                },
                {
                    "type": "object",
                    "properties": {
                        "start_line": { "type": "integer" }
                    }
                }
            ]
        }),
        defer_loading: false,
    }];

    let api_tools = build_tools(&defs);
    let parameters = &api_tools[0]["parameters"];

    assert!(parameters.get("allOf").is_none());
    assert_eq!(parameters["type"], json!("object"));
    assert_eq!(
        parameters["properties"]["file_path"]["type"],
        json!("string")
    );
    assert_eq!(
        parameters["properties"]["start_line"]["type"],
        json!(["integer", "null"])
    );
}

#[test]
fn build_responses_input_logs_oversized_native_compaction() {
    let oversized = "x".repeat(OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS + 1);
    let messages = vec![ChatMessage {
        role: Role::User,
        content: vec![ContentBlock::OpenAICompaction {
            encrypted_content: oversized,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];
    let mut logs = Vec::new();

    let items = build_responses_input_with_logger(&messages, |level, message| {
        logs.push((level, message.to_string()));
    });

    assert!(items.iter().any(|item| {
        item.get("type").and_then(|v| v.as_str()) == Some("message")
            && item.get("role").and_then(|v| v.as_str()) == Some("user")
    }));
    assert!(logs.iter().any(|(level, message)| {
        *level == OpenAiRequestLogLevel::Warn
            && message.contains("Dropping oversized native compaction payload")
    }));
}

#[test]
fn build_responses_input_replays_openai_reasoning_without_output_only_status() {
    let messages = vec![ChatMessage {
        role: Role::Assistant,
        content: vec![ContentBlock::OpenAIReasoning {
            id: "rs_123".to_string(),
            summary: vec!["Checked constraints.".to_string()],
            encrypted_content: Some("enc_reasoning".to_string()),
            status: Some("completed".to_string()),
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let items = build_responses_input(&messages);

    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["type"], json!("reasoning"));
    assert_eq!(items[0]["id"], json!("rs_123"));
    assert_eq!(items[0]["encrypted_content"], json!("enc_reasoning"));
    assert!(items[0].get("status").is_none());
    assert_eq!(
        items[0]["summary"],
        json!([{ "type": "summary_text", "text": "Checked constraints." }])
    );
}

#[test]
fn build_responses_input_replays_web_search_calls_and_downgrades_foreign_items() {
    let web_search_call = json!({
        "type": "web_search_call", "id": "ws_1", "status": "completed",
        "action": {"type": "search", "query": "jcode"}
    });
    let messages = vec![ChatMessage {
        role: Role::Assistant,
        content: vec![
            ContentBlock::ProviderNative {
                provider: "openai".to_string(),
                item: web_search_call.clone(),
            },
            ContentBlock::ProviderNative {
                provider: "anthropic".to_string(),
                item: json!({"type": "web_search_tool_result", "tool_use_id": "s", "content": [
                    {"type": "web_search_result", "url": "https://a.example", "title": "A", "encrypted_content": "ENC"}
                ]}),
            },
        ].into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let items = build_responses_input(&messages);

    assert_eq!(items.len(), 2);
    assert_eq!(items[0], web_search_call);
    assert_eq!(items[1]["type"], json!("message"));
    let text = items[1]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("https://a.example"), "{text}");
    assert!(!text.contains("ENC"));
}

/// Integration-level regression test for issue #687: the payload actually
/// sent to OpenAI must not carry `uniqueItems`.
///
/// The schema-level tests in `jcode-provider-core` cover normalization, but
/// the bug was that this whole request got rejected, so the guarantee is
/// worth asserting on the real tool payload, including after the strict
/// pass runs on top.
#[test]
fn build_tools_strips_unique_items_from_the_request_payload() {
    // The reporter's MCP schema (@tubealfred/mcp youtube_*_batch).
    let defs = vec![ToolDefinition {
        name: "mcp__tubealfred__youtube_channels_batch".to_string(),
        description: "Batch fetch channels".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "ids": {
                    "type": "array",
                    "items": { "type": "string" },
                    "minItems": 1,
                    "maxItems": 50,
                    "uniqueItems": true
                },
                "fields": { "type": ["string", "null"] }
            },
            "required": ["ids"]
        }),
        defer_loading: false,
    }];

    let api_tools = build_tools(&defs);
    let payload = serde_json::to_string(&api_tools).expect("serialize tools");
    assert!(
        !payload.contains("uniqueItems"),
        "the serialized request must not contain a keyword OpenAI rejects: {payload}"
    );

    // The tool is still usable: the parameter and its supported
    // constraints survive, so stripping did not gut the schema.
    let parameters = &api_tools[0]["parameters"];
    assert_eq!(parameters["properties"]["ids"]["type"], json!("array"));
    assert_eq!(
        parameters["properties"]["ids"]["items"]["type"],
        json!("string")
    );
    assert_eq!(parameters["properties"]["ids"]["minItems"], json!(1));
    assert_eq!(parameters["properties"]["ids"]["maxItems"], json!(50));
    assert!(
        parameters["required"]
            .as_array()
            .expect("required array")
            .contains(&json!("ids")),
        "ids must stay required"
    );
}

fn deferred_def(name: &str) -> ToolDefinition {
    ToolDefinition::new(name, "d", json!({"type":"object","properties":{}})).deferred()
}

fn msg(role: Role, content: Vec<ContentBlock>) -> ChatMessage {
    ChatMessage {
        role,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    }
}

#[test]
fn build_tools_omits_deferred_definitions() {
    let defs = vec![
        ToolDefinition::new("bash", "b", json!({"type":"object","properties":{}})),
        deferred_def("mcp__weather__forecast"),
    ];
    let tools = build_tools(&defs);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], json!("bash"));
}

#[test]
fn tool_reference_inserts_additional_tools_after_its_output() {
    let messages = vec![
        msg(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "call_1".into(),
                name: "mcp_search".into(),
                input: json!({"query": "weather"}),
                thought_signature: None,
            }],
        ),
        msg(
            Role::User,
            vec![
                ContentBlock::ToolResult {
                    tool_use_id: "call_1".into(),
                    content: "found".into(),
                    is_error: None,
                },
                ContentBlock::ToolReference {
                    tool_use_id: "call_1".into(),
                    tool_name: "mcp__weather__forecast".into(),
                },
                ContentBlock::ToolReference {
                    tool_use_id: "call_1".into(),
                    tool_name: "mcp__gone__tool".into(),
                },
            ],
        ),
        msg(
            Role::User,
            vec![ContentBlock::Text {
                text: "go".into(),
                cache_control: None,
            }],
        ),
    ];
    let tools = vec![deferred_def("mcp__weather__forecast")];
    let mut input = build_responses_input(&messages);
    let before = input.clone();
    insert_additional_tools(&mut input, &messages, &tools);

    assert_eq!(input.len(), before.len() + 1);
    let pos = input
        .iter()
        .position(|item| item["type"] == json!("additional_tools"))
        .expect("additional_tools item");
    assert_eq!(input[pos - 1]["type"], json!("function_call_output"));
    assert_eq!(input[pos]["role"], json!("developer"));
    let loaded: Vec<&str> = input[pos]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(loaded, vec!["mcp__weather__forecast"]);
    // Everything before the insertion point is unchanged (cache prefix).
    assert_eq!(&input[..pos], &before[..pos]);
}

#[test]
fn tool_reference_without_deferred_definition_is_ignored() {
    let messages = vec![msg(
        Role::User,
        vec![ContentBlock::ToolReference {
            tool_use_id: "call_1".into(),
            tool_name: "mcp__weather__forecast".into(),
        }],
    )];
    let mut input = build_responses_input(&messages);
    let before = input.clone();
    insert_additional_tools(&mut input, &messages, &[]);
    assert_eq!(input, before);
}
