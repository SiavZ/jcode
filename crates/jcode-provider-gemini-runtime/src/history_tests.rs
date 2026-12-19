// Purpose: Verify history conversion for signed, partly signed and unsigned tool calls and their results.
// Invariants: Keep each original signature, carry it only forward and require matching text downgrades for calls and results.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/history_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// └── external: serde_json [test]
use super::*;
use jcode_base::message::{ContentBlock, Message, Role};

#[test]
fn build_contents_replays_thought_signature_on_function_call() {
    // Gemini 3 (Antigravity Cloud Code backend) rejects function calls that
    // omit the original thoughtSignature on later turns. Verify the signature
    // captured on the ToolUse block is replayed verbatim on the functionCall
    // part. A later unsigned call inherits the most recent real signature so the
    // backend (which 400s a fully-unsigned turn) accepts it (issue #339).
    let messages = vec![
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_sig".to_string(),
                name: "read".to_string(),
                input: json!({"path":"README.md"}),
                thought_signature: Some("SIGNATURE_ABC".to_string()),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_nosig".to_string(),
                name: "bash".to_string(),
                input: json!({"command":"ls"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let contents = build_contents(&messages);
    assert_eq!(
        contents[0].parts[0].thought_signature.as_deref(),
        Some("SIGNATURE_ABC"),
        "signature must be replayed on the matching function call part"
    );
    assert_eq!(
        contents[1].parts[0].thought_signature.as_deref(),
        Some("SIGNATURE_ABC"),
        "an unsigned later call must inherit the most recent real signature so \
         the backend does not reject a fully-unsigned turn"
    );
}

#[test]
fn build_contents_replays_every_signature_across_multi_tool_history() {
    // Regression guard for the Antigravity/Cloud Code 400
    // ("Function call is missing a thought_signature ... position 5"): the
    // backend validates *every* functionCall in the replayed history, not just
    // the latest one. A multi-turn transcript where an earlier tool_use drops
    // its signature is exactly what triggers the field failure, so assert that
    // each captured signature survives serialization onto its matching part.
    let signatures = ["SIG_A", "SIG_B", "SIG_C"];
    let mut messages = Vec::new();
    for (idx, sig) in signatures.iter().enumerate() {
        messages.push(Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: format!("call_{idx}"),
                name: "bash".to_string(),
                input: json!({ "command": format!("echo {idx}") }),
                thought_signature: Some(sig.to_string()),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        });
        messages.push(Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: format!("call_{idx}"),
                content: format!("out {idx}"),
                is_error: Some(false),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        });
    }

    let contents = build_contents(&messages);
    let replayed: Vec<Option<&str>> = contents
        .iter()
        .flat_map(|content| content.parts.iter())
        .filter(|part| part.function_call.is_some())
        .map(|part| part.thought_signature.as_deref())
        .collect();
    assert_eq!(
        replayed,
        vec![Some("SIG_A"), Some("SIG_B"), Some("SIG_C")],
        "every functionCall in the history must carry its captured thought_signature, \
         not just the most recent one"
    );
}

#[test]
fn build_contents_carries_first_signature_onto_unsigned_same_turn_siblings() {
    // Issue #339: when Gemini-3 emits MULTIPLE function calls in ONE turn it
    // signs only the first; the siblings persist without a signature. The
    // Antigravity/Cloud Code backend then rejects the unsigned siblings with
    // "Function call is missing a thought_signature ... position N". Verify the
    // first call's signature is carried forward onto same-turn siblings that
    // lack one (the backend accepts a replayed signature on sibling calls).
    let messages = vec![Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::ToolUse {
                id: "call_todo".to_string(),
                name: "todo".to_string(),
                input: json!({ "items": ["a", "b"] }),
                thought_signature: Some("SIG_TURN_1".to_string()),
            },
            ContentBlock::ToolUse {
                id: "call_bash".to_string(),
                name: "bash".to_string(),
                input: json!({ "command": "ls" }),
                thought_signature: None,
            },
            ContentBlock::ToolUse {
                id: "call_write".to_string(),
                name: "write".to_string(),
                input: json!({ "path": "a.txt", "content": "hi" }),
                thought_signature: None,
            },
        ]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let contents = build_contents(&messages);
    let replayed: Vec<Option<&str>> = contents
        .iter()
        .flat_map(|content| content.parts.iter())
        .filter(|part| part.function_call.is_some())
        .map(|part| part.thought_signature.as_deref())
        .collect();
    assert_eq!(
        replayed,
        vec![Some("SIG_TURN_1"), Some("SIG_TURN_1"), Some("SIG_TURN_1")],
        "every functionCall in a multi-call turn must carry a signature so the \
         backend does not reject unsigned siblings"
    );
}

#[test]
fn build_contents_carries_signature_forward_across_turns_for_unsigned_calls() {
    // Issue #339: the Antigravity/Cloud Code backend 400s an assistant turn
    // whose function calls are ALL unsigned. A later turn made entirely of
    // locally synthesized / unsigned tool calls (auto-poke continuation, batch,
    // manual tool use, or an imported pre-signature session) must inherit the
    // most recent real signature from earlier in the conversation so at least
    // one call carries a signature and the backend accepts the turn.
    let messages = vec![
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "turn1".to_string(),
                name: "read".to_string(),
                input: json!({ "path": "README.md" }),
                thought_signature: Some("SIG_TURN_1".to_string()),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "turn1".to_string(),
                content: "ok".to_string(),
                is_error: Some(false),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "turn2".to_string(),
                name: "bash".to_string(),
                input: json!({ "command": "ls" }),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let contents = build_contents(&messages);
    let last_turn_sig = contents
        .last()
        .and_then(|content| content.parts.first())
        .and_then(|part| part.thought_signature.as_deref());
    assert_eq!(
        last_turn_sig,
        Some("SIG_TURN_1"),
        "a fully-unsigned later turn must inherit the most recent real signature \
         so the backend does not reject it"
    );
}

#[test]
fn build_contents_leaves_unsigned_calls_unsigned_when_no_prior_signature_exists() {
    // If the conversation has never produced a real signature there is nothing
    // to carry; we must not fabricate one out of thin air.
    let messages = vec![Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "call".to_string(),
            name: "bash".to_string(),
            input: json!({ "command": "ls" }),
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let contents = build_contents(&messages);
    assert_eq!(
        contents[0].parts[0].thought_signature, None,
        "with no prior signature in the conversation, an unsigned call stays unsigned"
    );
}

#[test]
fn build_contents_preserves_tool_calls_and_results() {
    let messages = vec![
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call_1".to_string(),
                name: "read".to_string(),
                input: json!({"path":"README.md"}),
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
                content: "ok".to_string(),
                is_error: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let contents = build_contents(&messages);
    assert_eq!(contents.len(), 2);
    assert_eq!(contents[0].role, "model");
    assert_eq!(contents[1].role, "user");
    assert_eq!(
        contents[0].parts[0].function_call.as_ref().unwrap().name,
        "read"
    );
    assert_eq!(
        contents[1].parts[0]
            .function_response
            .as_ref()
            .unwrap()
            .name,
        "read"
    );
}

#[test]
fn build_contents_normalizes_non_object_tool_call_args_for_gemini_struct() {
    let messages = vec![Message {
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "call_primitive".to_string(),
            name: "read".to_string(),
            input: json!(20),
            thought_signature: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let contents = build_contents(&messages);
    assert_eq!(
        contents[0].parts[0].function_call.as_ref().unwrap().args,
        json!({})
    );
}

/// Issues #482 / #518: carrying a signature forward only works if the history
/// contains at least one real signature. A conversation where *nothing* was ever
/// signed has none to carry, so every turn 400s with no way out. The recovery
/// policy must downgrade tool calls to text so the turn can complete.
#[test]
fn fully_unsigned_history_has_no_signature_to_replay() {
    let messages = unsigned_tool_history();
    let contents = jcode_provider_gemini::build_contents(&messages);
    let signed_calls = contents
        .iter()
        .flat_map(|content| content.parts.iter())
        .filter(|part| part.function_call.is_some() && part.thought_signature.is_some())
        .count();
    assert_eq!(
        signed_calls, 0,
        "a fully unsigned history cannot produce a signed call; this is the \
         dead-end the downgrade policy exists to escape"
    );
}

#[test]
fn downgrade_policy_removes_every_function_call_part() {
    let messages = unsigned_tool_history();
    let contents = jcode_provider_gemini::build_contents_with_signature_policy(
        &messages,
        jcode_provider_gemini::SignaturePolicy::DowngradeToolCallsToText,
    );
    let parts: Vec<_> = contents
        .iter()
        .flat_map(|content| content.parts.iter())
        .collect();
    assert!(
        parts
            .iter()
            .all(|part| part.function_call.is_none() && part.function_response.is_none()),
        "downgrade must leave no functionCall/functionResponse part for the \
         backend to reject"
    );
    // The content must survive as text, otherwise the retry loses the whole
    // conversation and the model repeats work.
    let text = parts
        .iter()
        .filter_map(|part| part.text.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("bash"), "tool name should survive: {text}");
    assert!(text.contains("ls"), "tool args should survive: {text}");
    assert!(
        text.contains("total 0"),
        "tool result should survive: {text}"
    );
}

#[test]
fn missing_thought_signature_errors_are_recognized_from_backend_bodies() {
    // Exact bodies reported in #482 and #518.
    assert!(jcode_provider_gemini::is_missing_thought_signature_error(
        "Antigravity generateContent failed (HTTP 400 Bad Request): {\"error\": {\"code\": 400, \
         \"message\": \"Function call is missing a thought_signature in functionCall parts. This \
         is required for tools to work correctly, and missing thought_signature may lead to \
         degraded model performance. Additional data, function call [default_api:bash], position \
         7.\", \"status\": \"INVALID_ARGUMENT\"}}"
    ));
    assert!(jcode_provider_gemini::is_missing_thought_signature_error(
        "missing a thoughtSignature"
    ));
    // Unrelated failures must not trigger the lossy downgrade retry.
    assert!(!jcode_provider_gemini::is_missing_thought_signature_error(
        "Antigravity generateContent failed (HTTP 429): rate limit exceeded"
    ));
    assert!(!jcode_provider_gemini::is_missing_thought_signature_error(
        "MALFORMED_FUNCTION_CALL"
    ));
}

/// An assistant tool call plus its result, with no thought signature anywhere.
fn unsigned_tool_history() -> Vec<Message> {
    vec![
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call1".to_string(),
                name: "bash".to_string(),
                input: json!({ "command": "ls" }),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "call1".to_string(),
                content: "total 0".to_string(),
                is_error: Some(false),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ]
}
