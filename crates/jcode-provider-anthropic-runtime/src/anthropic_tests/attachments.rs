// Purpose: Verify ordering of parallel and delayed results carrying images and labels.
// Invariants: Keep every attachment with its original tool id and preserve contiguous result blocks.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/attachments.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

pub(super) fn parallel_image_ids(
    provider: &AnthropicProvider,
) -> std::collections::HashSet<String> {
    // Regression for Anthropic 400: "`tool_use` ids were found without `tool_result`
    // blocks immediately after". When the assistant issues several parallel `read`
    // calls that return images, each tool result is stored as its own user message in
    // the form [tool_result, image, "[Attached image ...]" text]. After merging the
    // consecutive user messages, the sibling label text blocks were wedged between the
    // tool_results, which Anthropic rejects. The label must be folded into the
    // tool_result content so every tool_result stays contiguous.

    let make_image_result = |id: &str, label: &str| Message {
        role: Role::User,
        content: vec![
            ContentBlock::ToolResult {
                tool_use_id: id.to_string(),
                content: format!("Image: {label}"),
                is_error: None,
            },
            ContentBlock::Image {
                media_type: "image/png".to_string(),
                data: "AAAA".to_string(),
            },
            ContentBlock::Text {
                text: format!(
                    "[Attached image associated with the preceding tool result: {label}]"
                ),
                cache_control: None,
            },
        ]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    };

    let messages = vec![
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::ToolUse {
                    id: "tool_a".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "a.png"}),
                    thought_signature: None,
                },
                ContentBlock::ToolUse {
                    id: "tool_b".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "b.png"}),
                    thought_signature: None,
                },
                ContentBlock::ToolUse {
                    id: "tool_c".to_string(),
                    name: "read".to_string(),
                    input: serde_json::json!({"file_path": "c.png"}),
                    thought_signature: None,
                },
            ]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        make_image_result("tool_a", "a.png"),
        make_image_result("tool_b", "b.png"),
        make_image_result("tool_c", "c.png"),
    ];

    let formatted = provider.format_messages(&messages, false, &[]);

    // assistant message + merged user tool_result message
    assert_eq!(formatted.len(), 2);
    let user_msg = &formatted[1];
    assert_eq!(user_msg.role, "user");

    // Every block in the user message must be a tool_result (no sibling text blocks
    // wedged between them), and all three tool_use ids must be present.
    let mut seen = std::collections::HashSet::new();
    for block in &user_msg.content {
        match block {
            ApiContentBlock::ToolResult {
                tool_use_id,
                content,
                ..
            } => {
                seen.insert(tool_use_id.clone());
                // Each image tool_result should carry its image and folded label text.
                match content {
                    ToolResultContent::Blocks(blocks) => {
                        assert!(
                            blocks
                                .iter()
                                .any(|b| matches!(b, ToolResultContentBlock::Image { .. })),
                            "image tool_result should contain an image block"
                        );
                        assert!(
                            blocks.iter().any(|b| matches!(
                                b,
                                ToolResultContentBlock::Text { text }
                                    if text.contains("[Attached image associated")
                            )),
                            "label text should be folded into the tool_result content"
                        );
                    }
                    ToolResultContent::Text(_) => {
                        panic!("image tool_result should use block content")
                    }
                }
            }
            _ => panic!("expected only tool_result blocks in the user message"),
        }
    }
    seen
}

/// Reported 400: "`tool_use` ids were found without `tool_result` blocks
/// immediately after". The calls do have results, but a message was written
/// between the call and its results (a user interjection or a reload
/// continuation), so the results are not in the next message. Every
/// tool_use must still be answered in the very next user message.
pub(super) fn interleaved_calls(provider: &AnthropicProvider) -> Vec<ApiMessage> {
    let msg = |role, content: Vec<ContentBlock>| Message {
        role,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    let tool_use = |id: &str| ContentBlock::ToolUse {
        id: id.to_string(),
        name: "bash".to_string(),
        input: serde_json::json!({}),
        thought_signature: None,
    };
    let tool_result = |id: &str| ContentBlock::ToolResult {
        tool_use_id: id.to_string(),
        content: format!("output of {id}"),
        is_error: None,
    };
    let text = |t: &str| ContentBlock::Text {
        text: t.to_string(),
        cache_control: None,
    };
    let messages = vec![
        msg(Role::User, vec![text("go")]),
        // The real session: two assistant messages back to back, the second
        // with its own calls, answered right away; the first message's calls
        // were answered only after more turns were written.
        msg(
            Role::Assistant,
            vec![text("Checking."), tool_use("tool_a"), tool_use("tool_b")],
        ),
        msg(Role::Assistant, vec![tool_use("tool_c")]),
        msg(Role::User, vec![tool_result("tool_c")]),
        msg(Role::Assistant, vec![text("Working on it.")]),
        msg(Role::User, vec![text("also check the logs")]),
        msg(Role::User, vec![tool_result("tool_b")]),
        msg(Role::User, vec![tool_result("tool_a")]),
        msg(Role::Assistant, vec![text("Done.")]),
    ];

    let formatted = provider.format_messages(&messages, false, &[]);
    for (i, m) in formatted.iter().enumerate() {
        let uses: Vec<&String> = m
            .content
            .iter()
            .filter_map(|b| match b {
                ApiContentBlock::ToolUse { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        if uses.is_empty() {
            continue;
        }
        let next = formatted
            .get(i + 1)
            .expect("a message follows every tool_use");
        assert_eq!(next.role, "user");
        for id in uses {
            assert!(
                next.content.iter().any(|b| matches!(
                    b,
                    ApiContentBlock::ToolResult { tool_use_id, .. } if tool_use_id == id
                )),
                "tool_use {id} has no tool_result immediately after: {}",
                serde_json::to_string_pretty(&formatted).unwrap()
            );
        }
    }
    // The real output is not lost.
    let all_text = serde_json::to_string(&formatted).unwrap();
    assert!(
        ["tool_a", "tool_b", "tool_c"]
            .iter()
            .all(|id| all_text.contains(&format!("output of {id}")))
    );
    formatted
}

/// A late tool_result must carry the blocks that belong to it (its image, the
/// image label and any deferred tool reference) when it is moved up, or the
/// model sees a partial tool output and the reference is dropped.
fn late_result_conversation(attachments: Vec<ContentBlock>) -> Vec<Message> {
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
    let mut late = vec![ContentBlock::ToolResult {
        tool_use_id: "tool_a".to_string(),
        content: "output of tool_a".to_string(),
        is_error: None,
    }];
    late.extend(attachments);
    late.push(text("unrelated note"));
    vec![
        msg(Role::User, vec![text("go")]),
        msg(
            Role::Assistant,
            vec![ContentBlock::ToolUse {
                id: "tool_a".to_string(),
                name: "mcp_search".to_string(),
                input: serde_json::json!({}),
                thought_signature: None,
            }],
        ),
        msg(Role::User, vec![text("also check the logs")]),
        msg(Role::Assistant, vec![text("Working on it.")]),
        msg(Role::User, late),
        msg(Role::Assistant, vec![text("Done.")]),
    ]
}

pub(super) fn image_and_label(provider: &AnthropicProvider, label: &str) -> Vec<ApiMessage> {
    let messages = late_result_conversation(vec![
        ContentBlock::Image {
            media_type: "image/png".to_string(),
            data: "aW1n".to_string(),
        },
        ContentBlock::Text {
            text: label.to_string(),
            cache_control: None,
        },
    ]);
    let formatted = provider.format_messages(&messages, false, &[]);
    let dump = serde_json::to_string_pretty(&formatted).unwrap();

    assert_eq!(formatted[1].role, "assistant");
    let answer = &formatted[2];
    assert_eq!(answer.role, "user");
    let ApiContentBlock::ToolResult {
        tool_use_id,
        content: ToolResultContent::Blocks(blocks),
        ..
    } = &answer.content[0]
    else {
        panic!("result with image blocks must follow the tool_use: {dump}");
    };
    assert_eq!(tool_use_id, "tool_a");
    assert!(
        matches!(&blocks[..], [
            ToolResultContentBlock::Text { text: out },
            ToolResultContentBlock::Image { .. },
            ToolResultContentBlock::Text { text: l },
        ] if out == "output of tool_a" && l == label),
        "image and label must sit right after the result: {dump}"
    );
    // Nothing of the tool output is left behind in the later message.
    let later = &formatted[4];
    assert_eq!(later.role, "user");
    assert!(
        matches!(&later.content[..], [ApiContentBlock::Text { text, .. }] if text == "unrelated note"),
        "later message must keep only its unrelated text: {dump}"
    );
    formatted
}

pub(super) fn assert_ids(seen: std::collections::HashSet<String>, expected: [&str; 3]) {
    assert_eq!(
        seen,
        expected
            .iter()
            .map(|s| s.to_string())
            .collect::<std::collections::HashSet<_>>()
    );
}
