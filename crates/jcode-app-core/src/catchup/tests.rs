// Purpose: Check attention status and freshness decisions and the sections of a rendered brief.
// Invariants: Only a newer session requiring attention qualifies for catch-up.
// Outbound module/file tree:
// crates/jcode-app-core/src/catchup/tests.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// └── external: serde_json [test]
use super::{build_brief, needs_catchup_with_seen, render_markdown};
use crate::message::{ContentBlock, Role};
use crate::session::{Session, SessionStatus};

#[test]
fn needs_catchup_requires_attention_status_and_newer_than_seen() {
    assert!(needs_catchup_with_seen(10, Some(9), &SessionStatus::Closed));
    assert!(!needs_catchup_with_seen(
        10,
        Some(10),
        &SessionStatus::Closed
    ));
    assert!(!needs_catchup_with_seen(10, None, &SessionStatus::Active));
}

#[test]
fn render_markdown_includes_key_sections() {
    let mut session = Session::create(None, Some("catchup".to_string()));
    session.short_name = Some("fox".to_string());
    session.status = SessionStatus::Closed;
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "Implement the catch up side panel".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "Searched the relevant session picker code.".to_string(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool_1".to_string(),
            name: "read".to_string(),
            input: serde_json::json!({"file_path": "src/tui/session_picker.rs"}),
            thought_signature: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "Implemented the first pass and left a few follow-up notes.".to_string(),
            cache_control: None,
        }],
    );
    let brief = build_brief(&session);
    let markdown = render_markdown(&session, Some("session_otter"), Some((1, 3)), &brief);
    assert!(markdown.contains("# Catch Up"));
    assert!(markdown.contains("## Your last prompt"));
    assert!(markdown.contains("## What happened"));
    assert!(markdown.contains("## Latest agent response"));
    assert!(markdown.contains("## Needs from you"));
    assert!(markdown.contains("```mermaid"));
}
