// Purpose: Format incomplete tool exchanges and inspect synthetic, displaced and sanitized results.
// Invariants: Every tool use must have a matching next-message result without losing valid output.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/repairs.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

/// Assert the formatted history alternates roles and that every tool_use is
/// answered by a tool_result in the immediately following user message.
pub(super) fn assert_tool_uses_answered_in_next_message(formatted: &[ApiMessage]) {
    for pair in formatted.windows(2) {
        assert_ne!(pair[0].role, pair[1].role, "roles must alternate");
    }
    for (i, msg) in formatted.iter().enumerate() {
        if msg.role != "assistant" {
            continue;
        }
        for block in &msg.content {
            let ApiContentBlock::ToolUse { id, .. } = block else {
                continue;
            };
            let next = formatted
                .get(i + 1)
                .unwrap_or_else(|| panic!("tool_use {id} has no next message"));
            assert_eq!(next.role, "user", "tool_use {id} not followed by user");
            assert!(
                next.content.iter().any(|b| matches!(
                    b,
                    ApiContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == id
                )),
                "tool_use {id} not answered in message {}",
                i + 1
            );
        }
    }
}

pub(super) fn interrupted_ids(provider: &AnthropicProvider) -> std::collections::HashSet<String> {
    // Create messages with a dangling tool_use (no corresponding tool_result)
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Text {
                    text: "Let me check".to_string(),
                    cache_control: None,
                },
                ContentBlock::ToolUse {
                    id: "tool_123".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({"command": "ls"}),
                    thought_signature: None,
                },
                ContentBlock::ToolUse {
                    id: "tool_456".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "/tmp/test"}),
                    thought_signature: None,
                },
            ]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        // Missing tool_results for tool_123 and tool_456!
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    // Should have 3 messages:
    // 1. User: "Hello"
    // 2. Assistant: text + tool_uses
    // 3. User: synthetic tool_results for the dangling tool_uses
    assert_eq!(formatted.len(), 3);

    // Check the synthetic tool_result message
    let synthetic_msg = &formatted[2];
    assert_eq!(synthetic_msg.role, "user");
    assert_eq!(synthetic_msg.content.len(), 2);

    // Verify both tool_results are present
    let mut found_ids = std::collections::HashSet::new();
    for block in &synthetic_msg.content {
        if let ApiContentBlock::ToolResult {
            tool_use_id,
            is_error,
            content,
        } = block
        {
            found_ids.insert(tool_use_id.clone());
            assert!(is_error);
            match content {
                ToolResultContent::Text(t) => assert!(t.contains("interrupted")),
                ToolResultContent::Blocks(_) => panic!("Expected text content"),
            }
        } else {
            panic!("Expected ToolResult block");
        }
    }
    found_ids
}

pub(super) fn orphaned_result(provider: &AnthropicProvider) -> ApiMessage {
    // Mirrors a real stuck session: the assistant called tool_a, the interrupt
    // repair answered it, then a late result for a tool_use that is not in the
    // transcript was persisted right after. Anthropic 400s on that orphan.
    let msg = |role, content: Vec<ContentBlock>| Message {
        role,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let messages = vec![
        msg(
            Role::User,
            vec![ContentBlock::Text {
                text: "go".to_string(),
                cache_control: None,
            }],
        ),
        msg(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "tool_a".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({}),
                thought_signature: None,
            }],
        ),
        msg(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "tool_a".to_string(),
                content: "ok".to_string(),
                is_error: None,
            }],
        ),
        msg(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "tool_ghost".to_string(),
                content: "no leftovers".to_string(),
                is_error: None,
            }],
        ),
    ];

    let formatted = provider.format_messages(&messages, false, &[]);
    let last = formatted.last().unwrap();
    assert_eq!(last.role, "user");
    assert!(matches!(
        &last.content[0],
        ApiContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == "tool_a"
    ));
    for block in &last.content {
        if let ApiContentBlock::ToolResult { tool_use_id, .. } = block {
            assert_ne!(tool_use_id, "tool_ghost");
        }
    }
    formatted.into_iter().last().unwrap()
}

pub(super) fn displaced_result(provider: &AnthropicProvider) -> Vec<ApiMessage> {
    // The only result for tool_x arrives after another assistant turn. The
    // dangling repair sees a result somewhere and skips it, and the orphan
    // rewrite turns the late result into text, so tool_x would otherwise be
    // left without a tool_result right after it (HTTP 400).
    let msg = |role, content: Vec<ContentBlock>| Message {
        role,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let text = |t: &str| ContentBlock::Text {
        text: t.to_string(),
        cache_control: None,
    };
    let messages = vec![
        msg(Role::User, vec![text("go")]),
        msg(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "tool_x".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({}),
                thought_signature: None,
            }],
        ),
        msg(Role::User, vec![text("are you there?")]),
        msg(Role::Assistant, vec![text("yes")]),
        msg(
            Role::User,
            vec![ContentBlock::ToolResult {
                tool_use_id: "tool_x".to_string(),
                content: "late output".to_string(),
                is_error: None,
            }],
        ),
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    let next = &formatted[2];
    assert_eq!(formatted[1].role, "assistant");
    assert_eq!(next.role, "user");
    // The late result is now moved up to directly follow its call (real
    // output, not a synthetic error), ahead of the interjected user text.
    assert!(matches!(
        &next.content[0],
        ApiContentBlock::ToolResult { tool_use_id, is_error: false, .. } if tool_use_id == "tool_x"
    ));
    assert!(next.content.iter().any(|b| matches!(
        b,
        ApiContentBlock::Text { text, .. } if text == "are you there?"
    )));
    let dump = serde_json::to_string(&formatted).unwrap();
    assert!(dump.contains("late output"), "{dump}");
    assert!(
        !dump.contains("Recovered orphaned tool output"),
        "the result was paired, nothing should be rewritten: {dump}"
    );

    formatted
}

pub(super) fn assert_original_output(provider: &AnthropicProvider, file: &str) {
    // Create messages where tool_use has a corresponding tool_result
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "tool_123".to_string(),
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
                tool_use_id: "tool_123".to_string(),
                content: "file1.txt\nfile2.txt".to_string(),
                is_error: Some(false),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    // Should have exactly 3 messages (no synthetic ones added)
    assert_eq!(formatted.len(), 3);

    // The last message should be the actual tool_result, not synthetic
    let last_msg = &formatted[2];
    if let ApiContentBlock::ToolResult { content, .. } = &last_msg.content[0] {
        match content {
            ToolResultContent::Text(t) => assert!(t.contains(file)),
            ToolResultContent::Blocks(_) => panic!("Expected text content"),
        }
    } else {
        panic!("Expected ToolResult block");
    }
}

pub(super) fn assert_paired_id(provider: &AnthropicProvider, sanitized_id: &str) {
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "chatcmpl-BF2xX.tool_call.0".to_string(),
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
                tool_use_id: "chatcmpl-BF2xX.tool_call.0".to_string(),
                content: "file1.txt".to_string(),
                is_error: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    for msg in &formatted {
        for block in &msg.content {
            match block {
                ApiContentBlock::ToolUse { id, .. } => {
                    assert_eq!(id, sanitized_id);
                }
                ApiContentBlock::ToolResult { tool_use_id, .. } => {
                    assert_eq!(tool_use_id, sanitized_id);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn assert_dangling_id(provider: &AnthropicProvider, sanitized_id: &str) {
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "call.with.dots".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "crash"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    for msg in &formatted {
        for block in &msg.content {
            match block {
                ApiContentBlock::ToolUse { id, .. } => {
                    assert_eq!(id, sanitized_id);
                }
                ApiContentBlock::ToolResult { tool_use_id, .. } => {
                    assert_eq!(tool_use_id, sanitized_id);
                }
                _ => {}
            }
        }
    }
}
