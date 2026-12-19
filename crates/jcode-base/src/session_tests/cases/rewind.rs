// Purpose: Match numbered rewind choices to the rendered transcript before and after undo.
// Invariants: Keep tool-result rows out of numbering and honor the newly selected boundary after restoration.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/rewind.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/rewind.rs
// └── external: serde_json [test]
use super::*;

/// Issue #432: `/rewind N` must interpret N against the same numbered list the
/// TUI shows, even in tool-heavy sessions where stored user-role tool-result
/// messages vastly outnumber real prompts.
#[test]
fn test_rewind_targets_match_rendered_transcript_numbering() {
    let mut session = Session::create_with_id(
        "session_rewind_numbering_test".to_string(),
        None,
        Some("rewind numbering".to_string()),
    );

    // Turn 1: prompt, assistant tool call, tool result, assistant answer.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "prompt-1".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool_1".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({"command": "ls"}),
            thought_signature: None,
        }],
    );
    // Tool results are stored as user-role messages; the old index mapping
    // counted them as rewind targets even though the UI never numbers them.
    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "tool_1".to_string(),
            content: "file-a file-b".to_string(),
            is_error: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "answer-1".to_string(),
            cache_control: None,
        }],
    );

    // Turn 2: prompt + answer.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "prompt-2".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "answer-2".to_string(),
            cache_control: None,
        }],
    );

    // The numbered /rewind list shows user/assistant transcript entries only:
    // 1 prompt-1, 2 answer-1, 3 prompt-2, 4 answer-2.
    let rendered_targets: Vec<String> = render_messages(&session)
        .into_iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
        .map(|m| m.content)
        .collect();
    assert_eq!(
        rendered_targets,
        ["prompt-1", "answer-1", "prompt-2", "answer-2"]
    );

    let targets = session.rewind_target_stored_indices();
    assert_eq!(session.rewind_target_count(), 4);
    assert_eq!(targets.len(), 4);

    // Rewinding to entry 3 ("prompt-2") must keep everything through the
    // stored prompt-2 message (stored index 4 → len 5) and drop answer-2.
    assert_eq!(targets[2], 4);
    let mut rewound = session.clone();
    rewound.truncate_messages(targets[2] + 1);
    let remaining: Vec<String> = render_messages(&rewound)
        .into_iter()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
        .map(|m| m.content)
        .collect();
    assert_eq!(remaining, ["prompt-1", "answer-1", "prompt-2"]);

    // The old stored-message mapping counted the tool result as target 3,
    // which would have chopped the transcript mid-turn (the #432 bug).
    assert_eq!(
        session.stored_len_for_visible_conversation_message(3),
        Some(3),
        "sanity: raw stored counting diverges, which is why rewind must not use it"
    );
}

/// Issue #688: `/rewind N` after an undo must honour the new N, not repeat the
/// previous rewind's target.
///
/// The reporter described the second `/rewind N` in a session ignoring its
/// argument and landing wherever the first one did. #432 covered the *first*
/// rewind's numbering; nothing covered rewind -> undo -> rewind, which is the
/// sequence that loses transcript if the target list is computed once and
/// reused. Drive the real agent-side operations so the whole cycle is pinned.
#[test]
fn test_rewind_after_undo_uses_the_new_target_not_the_previous_one() {
    let mut session = Session::create_with_id(
        "session_rewind_repeat_test".to_string(),
        None,
        Some("rewind repeat".to_string()),
    );
    for turn in 1..=6 {
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("prompt-{turn}"),
                cache_control: None,
            }],
        );
        session.add_message(
            Role::Assistant,
            vec![ContentBlock::Text {
                text: format!("answer-{turn}"),
                cache_control: None,
            }],
        );
    }

    let numbered = |session: &Session| -> Vec<String> {
        render_messages(session)
            .into_iter()
            .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
            .map(|m| m.content)
            .collect()
    };

    let full = numbered(&session);
    assert_eq!(full.len(), 12);
    let before_rewind = session.messages.clone();

    // First rewind: to entry 4 ("answer-2").
    let targets = session.rewind_target_stored_indices();
    session.truncate_messages(targets[4 - 1] + 1);
    assert_eq!(numbered(&session).len(), 4);
    assert_eq!(numbered(&session).last().unwrap(), "answer-2");

    // Undo restores the full transcript, exactly as `Agent::undo_rewind` does.
    session.replace_messages(before_rewind);
    assert_eq!(
        numbered(&session),
        full,
        "undo must restore the original transcript"
    );

    // Second rewind to a *different, larger* N. The bug report says this lands
    // back on the first rewind's target; it must honour 11.
    let targets = session.rewind_target_stored_indices();
    assert_eq!(
        targets.len(),
        12,
        "targets must be recomputed against the restored transcript"
    );
    session.truncate_messages(targets[11 - 1] + 1);

    let after = numbered(&session);
    assert_eq!(
        after.len(),
        11,
        "rewind 11 must keep 11 entries, not fall back to the earlier target of 4"
    );
    assert_eq!(after.last().unwrap(), "prompt-6");
    assert_eq!(session.rewind_target_count(), 11);
}
