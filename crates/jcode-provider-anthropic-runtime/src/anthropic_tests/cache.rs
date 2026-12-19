// Purpose: Construct multi-exchange conversations and assert cache boundary placement.
// Invariants: Count system and message markers together and preserve existing tool content.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/cache.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// └── external: serde_json [test]
use super::*;

pub(super) fn two_messages() -> Vec<ApiMessage> {
    vec![
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "World".to_string(),
                cache_control: None,
            }],
        },
    ]
}

pub(super) fn assistant_reply() -> Vec<ApiMessage> {
    vec![
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Identity".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "assistant".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Hi there!".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "How are you?".to_string(),
                cache_control: None,
            }],
        },
    ]
}

pub(super) fn mixed_reply() -> Vec<ApiMessage> {
    // Assistant message with tool_use followed by text
    vec![
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Identity".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Run a command".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "assistant".to_string(),
            content: vec![
                ApiContentBlock::Text {
                    text: "Running command...".to_string(),
                    cache_control: None,
                },
                ApiContentBlock::ToolUse {
                    id: "tool_1".to_string(),
                    name: "bash".to_string(),
                    input: serde_json::json!({"command": "ls"}),
                    cache_control: None,
                },
            ],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Thanks".to_string(),
                cache_control: None,
            }],
        },
    ]
}

pub(super) fn key_conversation() -> Vec<ApiMessage> {
    // Non-OAuth path should now also get conversation cache breakpoints
    // (previously it returned early without calling add_message_cache_breakpoint)
    vec![
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Hello".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "assistant".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Hi there!".to_string(),
                cache_control: None,
            }],
        },
        ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: "Follow-up".to_string(),
                cache_control: None,
            }],
        },
    ]
}

pub(super) fn assert_only_assistant_cached(messages: &[ApiMessage]) {
    // Assistant message (index 2) should have cache_control
    if let ApiContentBlock::Text { cache_control, .. } = &messages[2].content[0] {
        assert!(cache_control.is_some());
    } else {
        panic!("Expected Text block");
    }

    // Other messages should NOT have cache_control
    for (i, msg) in messages.iter().enumerate() {
        if i == 2 {
            continue; // Skip the assistant message we just checked
        }
        for block in &msg.content {
            if let ApiContentBlock::Text { cache_control, .. } = block {
                assert!(
                    cache_control.is_none(),
                    "Message {} should not have cache_control",
                    i
                );
            }
        }
    }
}

pub(super) fn tool_use_cached(messages: &[ApiMessage]) -> bool {
    // The last block (ToolUse) in the assistant message should have cache_control
    // (we prefer the last block for maximum cache coverage)
    let assistant_msg = &messages[2];
    assistant_msg.content.iter().any(|block| {
        matches!(
            block,
            ApiContentBlock::ToolUse {
                cache_control: Some(_),
                ..
            }
        )
    })
}

pub(super) fn assert_oauth_system(result: Option<ApiSystem>) {
    if let Some(ApiSystem::Blocks(blocks)) = result {
        // 3 blocks: billing attribution, static (cached), dynamic (not cached).
        // No identity sentence: it made the model claim Jcode is built on the
        // Claude Agent SDK, and the billing block alone is enough for OAuth.
        assert_eq!(blocks.len(), 3);

        // Block 0: billing attribution (no cache)
        assert!(blocks[0].cache_control.is_none());
        assert!(blocks[0].text.starts_with("x-anthropic-billing-header: "));

        // Block 1: static (cached)
        assert!(blocks[1].cache_control.is_some());
        assert!(blocks[1].text.contains("static"));

        // Block 2: dynamic (not cached)
        assert!(blocks[2].cache_control.is_none());
        assert!(blocks[2].text.contains("dynamic"));

        assert!(
            !blocks.iter().any(|b| b.text.contains("Agent SDK")
                || b.text.contains("You are a Claude agent")
                || b.text.contains("You are Claude Code")),
            "OAuth system blocks must not inject a Claude identity sentence"
        );
    } else {
        panic!("Expected Blocks variant");
    }
}

pub(super) fn assert_key_system(result: Option<ApiSystem>) {
    if let Some(ApiSystem::Blocks(blocks)) = result {
        // Should have 2 blocks: static (cached), dynamic (not cached)
        assert_eq!(blocks.len(), 2);

        // Block 0: static (cached)
        assert!(blocks[0].cache_control.is_some());

        // Block 1: dynamic (not cached)
        assert!(blocks[1].cache_control.is_none());
    } else {
        panic!("Expected Blocks variant");
    }
}

// --- Cross-turn cache correctness tests ---
// These tests verify the two-marker sliding-window strategy that allows each turn
// to READ from the previous turn's conversation cache.

pub(super) fn count_message_cache_breakpoints(messages: &[ApiMessage]) -> usize {
    messages
        .iter()
        .flat_map(|m| &m.content)
        .filter(|b| {
            matches!(
                b,
                ApiContentBlock::Text {
                    cache_control: Some(_),
                    ..
                } | ApiContentBlock::ToolUse {
                    cache_control: Some(_),
                    ..
                }
            )
        })
        .count()
}

pub(super) fn cached_message_indices(messages: &[ApiMessage]) -> Vec<usize> {
    messages
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.content.iter().any(|b| {
                matches!(
                    b,
                    ApiContentBlock::Text {
                        cache_control: Some(_),
                        ..
                    } | ApiContentBlock::ToolUse {
                        cache_control: Some(_),
                        ..
                    }
                )
            })
        })
        .map(|(i, _)| i)
        .collect()
}

/// Helper to build a minimal conversation with N exchanges (user→assistant pairs).
/// Returns messages suitable for add_message_cache_breakpoint (includes a trailing user msg).
pub(super) fn build_conversation(exchanges: usize) -> Vec<ApiMessage> {
    let mut messages = vec![ApiMessage {
        role: "user".to_string(),
        content: vec![ApiContentBlock::Text {
            text: "identity".to_string(),
            cache_control: None,
        }],
    }];
    for i in 0..exchanges {
        messages.push(ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: format!("Question {}", i + 1),
                cache_control: None,
            }],
        });
        messages.push(ApiMessage {
            role: "assistant".to_string(),
            content: vec![ApiContentBlock::Text {
                text: format!("Answer {}", i + 1),
                cache_control: None,
            }],
        });
    }
    // Trailing user message (the current turn's input)
    messages.push(ApiMessage {
        role: "user".to_string(),
        content: vec![ApiContentBlock::Text {
            text: format!("Question {}", exchanges + 1),
            cache_control: None,
        }],
    });
    messages
}

// Turn 3: two assistant replies → two markers (READ prev + WRITE new)

// identity=0, user=1, assistant=2, user=3, assistant=4, user=5

pub(super) fn assert_read_write_indices(indices: &[usize]) {
    assert_eq!(
        indices.len(),
        2,
        "Two assistant messages → two cache markers"
    );
    assert!(
        indices.contains(&2),
        "Second-to-last assistant (READ marker) at index 2"
    );
    assert!(
        indices.contains(&4),
        "Last assistant (WRITE marker) at index 4"
    );
}

// THE KEY REGRESSION TEST: simulates turn N → turn N+1 and verifies that the
// assistant message from turn N still has cache_control in the turn N+1 request.
// Without this, the turn N cache snapshot is written but never read.

// Turn 2: one assistant reply

pub(super) fn assert_reuse(mut turn2: Vec<ApiMessage>) {
    // identity=0, user=1, assistant=2, user=3
    add_message_cache_breakpoint(&mut turn2);
    let turn2_cached = cached_message_indices(&turn2);
    assert_eq!(
        turn2_cached,
        vec![2],
        "Turn 2: cache marker at assistant index 2"
    );

    // The content of the assistant message from turn 2 (what gets written to cache)
    let cached_text = match &turn2[2].content[0] {
        ApiContentBlock::Text { text, .. } => text.clone(),
        _ => panic!("Expected text block"),
    };

    // Turn 3: same conversation + one more exchange (assistant[2] is now second-to-last)
    let mut turn3 = build_conversation(2);
    // identity=0, user=1, assistant=2(same as before), user=3, assistant=4(new), user=5
    add_message_cache_breakpoint(&mut turn3);
    let turn3_cached = cached_message_indices(&turn3);

    // CRITICAL: assistant at index 2 MUST still have cache_control in turn 3,
    // so Anthropic can serve a cache READ hit for the turn-2 snapshot.
    assert!(
        turn3_cached.contains(&2),
        "Turn 3 MUST keep cache_control on the turn-2 assistant message (index 2) \
             so Anthropic can serve a cache_read hit. Without this, turn-2's cache is \
             written but never read, wasting cache_creation tokens every turn."
    );
    assert!(
        turn3_cached.contains(&4),
        "Turn 3 must add cache_control on the new assistant message (index 4) to \
             write a fresh cache snapshot for turn 4 to read"
    );

    // Verify it's actually the same content (same assistant message, not a different one)
    match &turn3[2].content[0] {
        ApiContentBlock::Text {
            text,
            cache_control,
        } => {
            assert_eq!(text, &cached_text);
            assert!(cache_control.is_some(), "Must have cache_control set");
        }
        _ => panic!("Expected text block"),
    }
}

// Anthropic allows at most 4 cache_control parameters per request total
// (system blocks + tool definitions + message blocks).
// System: 1 (static block) + Tools: 1 (last tool) + Messages: up to 2 = 4 max.
// This test verifies messages never exceed 2 breakpoints.

pub(super) fn assert_marker_limit(exchanges: usize) {
    let mut messages = build_conversation(exchanges);
    add_message_cache_breakpoint(&mut messages);
    let count = count_message_cache_breakpoints(&messages);
    assert!(
        count <= 2,
        "Conversation with {} exchanges produced {} message breakpoints, exceeding \
                 the 2-message budget (system+tools use the other 2 of Anthropic's 4-limit)",
        exchanges,
        count
    );
}

pub(super) fn assert_uncached(messages: &[ApiMessage]) {
    // With only 2 messages, should not add cache control
    for msg in messages {
        for block in &msg.content {
            if let ApiContentBlock::Text { cache_control, .. } = block {
                assert!(cache_control.is_none());
            }
        }
    }
}

pub(super) fn split_system(oauth: bool) -> Option<ApiSystem> {
    let static_content = "This is static content";
    let dynamic_content = "This is dynamic content";
    build_system_param_split(static_content, dynamic_content, oauth)
}

// Turn 2: only one assistant reply exists → one marker (WRITE only)
pub(super) fn markers(exchanges: usize) -> Vec<usize> {
    let mut messages = build_conversation(exchanges);
    add_message_cache_breakpoint(&mut messages);
    cached_message_indices(&messages)
}

pub(super) fn assert_two_markers(exchanges: usize) {
    // 10 exchanges → still only 2 markers (within the 4-breakpoint API limit)
    let mut messages = build_conversation(exchanges);
    add_message_cache_breakpoint(&mut messages);

    let count = count_message_cache_breakpoints(&messages);
    assert_eq!(
        count, 2,
        "Should always place exactly 2 markers regardless of conversation length"
    );
}

pub(super) fn assert_key_marker(indices: &[usize]) {
    assert_eq!(
        indices,
        vec![1],
        "Non-OAuth path should add cache breakpoint to assistant message"
    );
}
