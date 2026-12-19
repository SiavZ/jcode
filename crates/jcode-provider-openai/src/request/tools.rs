// Purpose: Render native function schemas and insert additional tools after the referencing result.
// Invariants: Keep deferred definitions out of the eager list and apply strict normalization only to supported schemas.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/request/tools.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/openai_schema.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/request/tools.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-openai/src/request.rs
// └── crates/jcode-provider-openai/src/request/tests.rs
use jcode_message_types::{ContentBlock, Message as ChatMessage, ToolDefinition, sanitize_tool_id};
use jcode_provider_core::openai_schema::{
    openai_compatible_schema, schema_supports_strict, strict_normalize_schema,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub fn build_tools(tools: &[ToolDefinition]) -> Vec<Value> {
    tools
        .iter()
        .filter(|t| !t.defer_loading)
        .map(build_tool)
        .collect()
}

/// Build the Responses API function definition for one tool.
pub fn build_tool(t: &ToolDefinition) -> Value {
    let compatible_schema = openai_compatible_schema(&t.input_schema);
    let supports_strict = schema_supports_strict(&compatible_schema);
    let parameters = if supports_strict {
        strict_normalize_schema(&compatible_schema)
    } else {
        compatible_schema
    };
    serde_json::json!({
        "type": "function",
        "name": t.name,
        // Prompt-visible. Approximate token cost for this field:
        // t.description_token_estimate().
        "description": t.description,
        "strict": supports_strict,
        "parameters": parameters,
    })
}

/// Insert Responses `additional_tools` items for `ContentBlock::ToolReference`
/// blocks.
///
/// Deferred definitions are omitted from the top-level `tools` array (which
/// is part of the cached prefix). Each referenced deferred tool is instead
/// loaded at the point in the conversation where it was referenced, right
/// after the matching `function_call_output`, so earlier input items and the
/// cached prefix are unchanged. References to tools not in `tools` (for
/// example a server that has since disconnected) are dropped.
pub fn insert_additional_tools(
    input: &mut Vec<Value>,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
) {
    let deferred: HashMap<&str, &ToolDefinition> = tools
        .iter()
        .filter(|t| t.defer_loading)
        .map(|t| (t.name.as_str(), t))
        .collect();
    if deferred.is_empty() {
        return;
    }
    let mut by_call: Vec<(String, Vec<&ToolDefinition>)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for msg in messages {
        for block in &msg.content {
            let ContentBlock::ToolReference {
                tool_use_id,
                tool_name,
            } = block
            else {
                continue;
            };
            let Some(def) = deferred.get(tool_name.as_str()) else {
                continue;
            };
            if !seen.insert(def.name.as_str()) {
                continue;
            }
            let call_id = sanitize_tool_id(tool_use_id);
            match by_call.iter_mut().find(|(id, _)| *id == call_id) {
                Some((_, defs)) => defs.push(def),
                None => by_call.push((call_id, vec![def])),
            }
        }
    }
    for (call_id, defs) in by_call {
        let Some(pos) = input.iter().position(|item| {
            item.get("type").and_then(|v| v.as_str()) == Some("function_call_output")
                && item.get("call_id").and_then(|v| v.as_str()) == Some(call_id.as_str())
        }) else {
            continue;
        };
        input.insert(
            pos + 1,
            serde_json::json!({
                "type": "additional_tools",
                "role": "developer",
                "tools": defs.into_iter().map(build_tool).collect::<Vec<_>>(),
            }),
        );
    }
}
