// Purpose: Check tool identifiers, streamed JSON validation, optional intent and description estimates.
// Invariants: Preserve valid identifiers and keep malformed or explicit non-object arguments visible to validation.
// Outbound module/file tree:
// crates/jcode-base/src/message/tests/tools.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/lib.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn sanitize_tool_id_alphanumeric_passthrough() {
    assert_eq!(
        sanitize_tool_id("toolu_01XFDUDYJgAACzvnptvVer6u"),
        "toolu_01XFDUDYJgAACzvnptvVer6u"
    );
    assert_eq!(sanitize_tool_id("call_abc123"), "call_abc123");
    assert_eq!(
        sanitize_tool_id("call_1234567890_9876543210"),
        "call_1234567890_9876543210"
    );
}

#[test]
fn tool_call_intent_from_input_trims_optional_intent() {
    let input = serde_json::json!({
        "intent": "  Verify compact rendering  ",
        "command": "cargo test"
    });
    assert_eq!(
        ToolCall::intent_from_input(&input).as_deref(),
        Some("Verify compact rendering")
    );
    assert_eq!(
        ToolCall::intent_from_input(&serde_json::json!({"intent": "  "})),
        None
    );
}

#[test]
fn tool_call_normalizes_non_object_input_to_empty_object() {
    for input in [
        serde_json::Value::Null,
        serde_json::json!(20),
        serde_json::json!(false),
        serde_json::json!(["not", "an", "object"]),
        serde_json::json!("not an object"),
    ] {
        assert_eq!(
            ToolCall::normalize_input_to_object(input),
            serde_json::json!({})
        );
    }

    assert_eq!(
        ToolCall::normalize_input_to_object(serde_json::json!({"path":"README.md"})),
        serde_json::json!({"path":"README.md"})
    );
}

#[test]
fn tool_call_parses_empty_streamed_input_as_empty_object() {
    for raw in ["", "   "] {
        assert_eq!(
            ToolCall::parse_streamed_input_to_object(raw),
            serde_json::json!({}),
            "empty streamed input is a no-argument call: {raw:?}"
        );
    }

    assert_eq!(
        ToolCall::parse_streamed_input_to_object(r#"{"command":"echo ok"}"#),
        serde_json::json!({"command":"echo ok"})
    );
}

/// A model that streams `null` (or another non-object) for a tool's
/// arguments must get a validation error and schema correction, not a tool
/// run with silently empty arguments.
#[test]
fn tool_call_keeps_explicit_non_object_streamed_input_for_validation() {
    for (raw, kind) in [
        ("null", "null"),
        ("20", "number"),
        ("false", "boolean"),
        ("[]", "array"),
        ("\"oops\"", "string"),
    ] {
        let call = ToolCall {
            id: "call_non_object".to_string(),
            name: "bash".to_string(),
            input: ToolCall::parse_streamed_input_to_object(raw),
            intent: None,
            thought_signature: None,
        };
        let error = call
            .validation_error()
            .unwrap_or_else(|| panic!("{raw:?} must be rejected"));
        assert!(
            error.contains("arguments must be a JSON object") && error.contains(kind),
            "{raw:?}: {error}"
        );
    }
}

#[test]
fn tool_call_preserves_invalid_streamed_json_as_validation_error() {
    let input = ToolCall::parse_streamed_input_to_object("{");
    let call = ToolCall {
        id: "call_invalid_json".to_string(),
        name: "bash".to_string(),
        input,
        intent: None,
        thought_signature: None,
    };

    assert_eq!(
        call.validation_error().as_deref(),
        Some("Invalid tool call for 'bash': arguments must be a JSON object, got null.")
    );
}

#[test]
fn tool_call_validation_rejects_empty_name_and_non_object_input() {
    let empty_name = ToolCall {
        id: "call_1".to_string(),
        name: "".to_string(),
        input: serde_json::json!({}),
        intent: None,
        thought_signature: None,
    };
    assert_eq!(
        empty_name.validation_error().as_deref(),
        Some("Invalid tool call: tool name must not be empty.")
    );

    let primitive_args = ToolCall {
        id: "call_2".to_string(),
        name: "read".to_string(),
        input: serde_json::json!(20),
        intent: None,
        thought_signature: None,
    };
    assert_eq!(
        primitive_args.validation_error().as_deref(),
        Some("Invalid tool call for 'read': arguments must be a JSON object, got number.")
    );

    let valid = ToolCall {
        id: "call_3".to_string(),
        name: "read".to_string(),
        input: serde_json::json!({"path":"README.md"}),
        intent: None,
        thought_signature: None,
    };
    assert_eq!(valid.validation_error(), None);
}

#[test]
fn sanitize_tool_id_hyphens_passthrough() {
    assert_eq!(sanitize_tool_id("call-abc-123"), "call-abc-123");
    assert_eq!(
        sanitize_tool_id("tool_use-id_with-mixed"),
        "tool_use-id_with-mixed"
    );
}

#[test]
fn sanitize_tool_id_replaces_dots() {
    assert_eq!(
        sanitize_tool_id("chatcmpl-abc.def.ghi"),
        "chatcmpl-abc_def_ghi"
    );
    assert_eq!(sanitize_tool_id("call.123"), "call_123");
}

#[test]
fn sanitize_tool_id_replaces_colons() {
    assert_eq!(sanitize_tool_id("call:123:456"), "call_123_456");
}

#[test]
fn sanitize_tool_id_replaces_special_chars() {
    assert_eq!(
        sanitize_tool_id("id@with#special$chars"),
        "id_with_special_chars"
    );
    assert_eq!(sanitize_tool_id("id with spaces"), "id_with_spaces");
}

#[test]
fn sanitize_tool_id_empty_returns_unknown() {
    assert_eq!(sanitize_tool_id(""), "unknown");
}

#[test]
fn sanitize_tool_id_copilot_to_anthropic() {
    assert_eq!(
        sanitize_tool_id("chatcmpl-BF2xX.tool_call.0"),
        "chatcmpl-BF2xX_tool_call_0"
    );
}

#[test]
fn sanitize_tool_id_already_valid_unchanged() {
    let valid_ids = [
        "toolu_01XFDUDYJgAACzvnptvVer6u",
        "call_abc123",
        "fallback_text_call_call_1234567890_9876543210",
        "tool_123",
        "a",
        "A",
        "0",
        "_",
        "-",
        "a-b_c",
    ];
    for id in valid_ids {
        assert_eq!(sanitize_tool_id(id), id, "ID '{}' should be unchanged", id);
    }
}

#[test]
fn description_token_estimate_uses_chars_per_token_heuristic() {
    let def = ToolDefinition {
        name: "read".to_string(),
        description: "abcdwxyz".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
        defer_loading: false,
    };

    assert_eq!(def.description_token_estimate(), 2);
}
