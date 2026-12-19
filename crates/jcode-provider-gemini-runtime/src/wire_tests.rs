// Purpose: Check generated tool declarations, response feedback and system guidance for Gemini payloads.
// Invariants: Keep declared parameters while removing unsupported constraints and only append function guidance when tools are advertised.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/wire_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn build_tools_uses_function_declarations() {
    let defs = vec![ToolDefinition {
        name: "read".to_string(),
        description: "Read a file".to_string(),
        input_schema: json!({"type":"object","properties":{"path":{"type":"string"}}}),
        defer_loading: false,
    }];

    let built = build_tools(&defs).unwrap();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].function_declarations[0].name, "read");
}

fn schema_contains_key(schema: &Value, key: &str) -> bool {
    match schema {
        Value::Object(map) => {
            map.contains_key(key) || map.values().any(|value| schema_contains_key(value, key))
        }
        Value::Array(items) => items.iter().any(|value| schema_contains_key(value, key)),
        _ => false,
    }
}

#[test]
fn build_tools_rewrites_const_for_gemini_schema_compatibility() {
    let defs = vec![ToolDefinition {
        name: "batch".to_string(),
        description: "Batch tools".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "tool_calls": {
                    "type": "array",
                    "items": {
                        "oneOf": [
                            {
                                "type": "object",
                                "properties": {
                                    "tool": { "type": "string", "const": "read" },
                                    "file_path": { "type": "string" }
                                },
                                "required": ["tool", "file_path"]
                            }
                        ]
                    }
                }
            }
        }),
        defer_loading: false,
    }];

    let built = build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations[0].parameters;

    assert!(!schema_contains_key(parameters, "const"));
    // Gemini's schema proto models `anyOf` and has no `oneOf` field, so a
    // passed-through `oneOf` is an "Unknown name" HTTP 400. The two mean the
    // same thing for tool parameters, so the dialect renames rather than drops.
    assert!(!schema_contains_key(parameters, "oneOf"));
    assert_eq!(
        parameters["properties"]["tool_calls"]["items"]["anyOf"][0]["properties"]["tool"]["enum"],
        json!(["read"])
    );
}

#[test]
fn build_tools_strips_additional_properties_for_gemini_schema_compatibility() {
    // The Gemini Code Assist generateContent endpoint rejects `additionalProperties`
    // (and other draft-JSON-Schema keywords) with HTTP 400, so build_tools must
    // strip them recursively while preserving the rest of the schema.
    let defs = vec![ToolDefinition {
        name: "read".to_string(),
        description: "Reads a file".to_string(),
        input_schema: json!({
            "type": "object",
            "$schema": "http://json-schema.org/draft-07/schema#",
            "properties": {
                "file_path": { "type": "string" },
                "opts": {
                    "type": "object",
                    "properties": { "limit": { "type": "integer" } },
                    "additionalProperties": false
                }
            },
            "required": ["file_path"],
            "additionalProperties": false
        }),
        defer_loading: false,
    }];

    let built = build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations[0].parameters;

    assert!(!schema_contains_key(parameters, "additionalProperties"));
    assert!(!schema_contains_key(parameters, "$schema"));
    // Real schema content is preserved.
    assert_eq!(
        parameters["properties"]["file_path"]["type"],
        json!("string")
    );
    assert_eq!(
        parameters["properties"]["opts"]["properties"]["limit"]["type"],
        json!("integer")
    );
    assert_eq!(parameters["required"], json!(["file_path"]));
}

#[test]
fn parses_prompt_feedback_block_reason() {
    let response: VertexGenerateContentResponse = serde_json::from_value(json!({
        "promptFeedback": {
            "blockReason": "PROHIBITED_CONTENT",
            "blockReasonMessage": "Prompt violated policy"
        }
    }))
    .expect("parse prompt feedback");

    let feedback = response.prompt_feedback.expect("missing prompt feedback");
    assert_eq!(feedback.block_reason.as_deref(), Some("PROHIBITED_CONTENT"));
    assert_eq!(
        feedback.block_reason_message.as_deref(),
        Some("Prompt violated policy")
    );
}

#[test]
fn parses_candidate_finish_message() {
    let response: VertexGenerateContentResponse = serde_json::from_value(json!({
        "candidates": [
            {
                "finishReason": "SAFETY",
                "finishMessage": "Response blocked by safety filters"
            }
        ]
    }))
    .expect("parse candidate");

    let candidate = response
        .candidates
        .expect("missing candidates")
        .into_iter()
        .next()
        .expect("missing first candidate");
    assert_eq!(candidate.finish_reason.as_deref(), Some("SAFETY"));
    assert_eq!(
        candidate.finish_message.as_deref(),
        Some("Response blocked by safety filters")
    );
}

#[test]
fn developer_api_response_parses_without_code_assist_envelope() {
    // The Developer API returns the bare generateContent body; ensure it maps
    // onto the same response type the Code Assist envelope yields.
    let response: VertexGenerateContentResponse = serde_json::from_value(json!({
        "candidates": [
            {
                "content": {
                    "role": "model",
                    "parts": [{ "text": "hello from developer api" }]
                },
                "finishReason": "STOP"
            }
        ],
        "usageMetadata": {
            "promptTokenCount": 3,
            "candidatesTokenCount": 5
        }
    }))
    .expect("parse developer api response");

    let candidate = response
        .candidates
        .expect("missing candidates")
        .into_iter()
        .next()
        .expect("missing first candidate");
    assert_eq!(candidate.finish_reason.as_deref(), Some("STOP"));
    let text = candidate
        .content
        .expect("missing content")
        .parts
        .into_iter()
        .next()
        .and_then(|part| part.text)
        .expect("missing text");
    assert_eq!(text, "hello from developer api");
}

#[test]
fn system_instruction_tool_guard_only_applies_with_tools() {
    // Without tools, the system instruction is passed through unchanged.
    let plain = super::build_system_instruction_with_tool_guard("You are helpful.", false)
        .expect("system instruction present");
    let plain_text = plain.parts[0].text.clone().unwrap();
    assert_eq!(plain_text, "You are helpful.");
    assert!(!plain_text.contains("Function calling"));

    // With tools, the MALFORMED_FUNCTION_CALL prevention guidance is appended.
    let guarded = super::build_system_instruction_with_tool_guard("You are helpful.", true)
        .expect("system instruction present");
    let guarded_text = guarded.parts[0].text.clone().unwrap();
    assert!(guarded_text.starts_with("You are helpful."));
    assert!(guarded_text.contains("Function calling"));
    assert!(guarded_text.contains("native function call, not code"));
    assert!(guarded_text.contains("default_api."));
}

#[test]
fn system_instruction_tool_guard_with_empty_system_still_emits_guidance() {
    // An empty base system prompt plus tools must still carry the guard so the
    // model is steered away from pseudo-code tool calls.
    let guarded = super::build_system_instruction_with_tool_guard("", true)
        .expect("guard-only instruction present");
    let text = guarded.parts[0].text.clone().unwrap();
    assert!(text.contains("Function calling"));

    // Empty system and no tools yields no instruction at all.
    assert!(super::build_system_instruction_with_tool_guard("", false).is_none());
}

#[test]
fn build_tools_prunes_required_names_not_defined_in_the_same_object() {
    // Gemini rejects the whole generateContent request with HTTP 400 when a
    // `required` entry names a property the same object does not define
    // ("required fields ['label'] are not defined in the schema properties"),
    // which broke every tool-enabled request (issue #655).
    let defs = vec![ToolDefinition {
        name: "swarm".to_string(),
        description: "Coordinate agents".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": { "type": "string" },
                "label": { "type": "string" }
            },
            "required": ["action"],
            "anyOf": [
                {
                    "type": "object",
                    "required": ["action", "label"],
                    "properties": {
                        "action": { "type": "string", "enum": ["spawn"] }
                    }
                }
            ]
        }),
        defer_loading: false,
    }];

    let built = build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations[0].parameters;

    // Code Assist rejects a root `anyOf` beside `type`/`properties`
    // ("specified other fields alongside any_of"), so the GEMINI dialect now
    // flattens root combiners into the union object. The branch-only `label`
    // requirement must not leak into the root `required`.
    assert!(
        parameters.get("anyOf").is_none(),
        "root anyOf must be flattened for Code Assist"
    );
    assert_eq!(parameters["required"], json!(["action"]));
    assert_eq!(parameters["properties"]["label"]["type"], json!("string"));
    assert_eq!(parameters["properties"]["action"]["type"], json!("string"));
}

#[test]
fn build_tools_drops_a_required_array_left_empty_after_pruning() {
    let defs = vec![ToolDefinition {
        name: "noop".to_string(),
        description: "noop".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": { "a": { "type": "string" } },
            "required": ["missing"]
        }),
        defer_loading: false,
    }];

    let built = build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations[0].parameters;
    assert!(
        parameters.get("required").is_none(),
        "an empty `required` array is itself invalid for Gemini: {parameters}"
    );
}

#[test]
fn build_tools_prunes_required_when_the_object_declares_no_properties() {
    // The shared Gemini dialect prunes dangling requirements even without a
    // local `properties` map, including nested array items. Keep this runtime
    // integration assertion aligned with that policy. Valid requirements are
    // preserved by build_tools_prunes_required_names_not_defined_in_the_same_object.
    let defs = vec![ToolDefinition {
        name: "passthrough".to_string(),
        description: "passthrough".to_string(),
        input_schema: json!({
            "type": "object",
            "required": ["anything"]
        }),
        defer_loading: false,
    }];

    let built = build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations[0].parameters;
    assert!(
        parameters.get("required").is_none(),
        "requirements without declared properties must be pruned: {parameters}"
    );
    assert_eq!(parameters["type"], json!("object"));
}
