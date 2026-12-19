// Purpose: Check edit parsing, count overflow, compact previews and stacked transcript restoration.
// Invariants: Repeated edits retain their detail and ordinary prose must never become file activity.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// └── crates/jcode-tui/src/tui/ui.rs
#[test]
fn file_activity_counts_reject_overflow_and_invalid_wire_values() {
    assert_eq!(
        super::parse_file_activity_count::<u64>("18446744073709551615"),
        Some(u64::MAX)
    );
    assert_eq!(
        super::parse_file_activity_count::<u64>("18446744073709551616"),
        None
    );
    assert_eq!(
        super::parse_file_activity_count::<u32>("4294967295"),
        Some(u32::MAX)
    );
    assert_eq!(super::parse_file_activity_count::<u32>("4294967296"), None);
    assert_eq!(super::parse_file_activity_count::<u64>("-1"), None);
    assert_eq!(super::parse_file_activity_count::<u64>("unknown"), None);
}

use super::present_swarm_notification;
use crate::protocol::NotificationType;

#[test]
fn restored_file_activity_is_compact_and_retains_full_body() {
    let notices = [
        "⚠ File activity: /home/jeremy/jcode/src/parser.rs \u{2014} overlapping lines \u{2014} moss just edited this file you previously worked with: edited lines 2-9 \u{2014} intent: fix parser",
        "⚠️ File activity: /home/jeremy/jcode/src/parser.rs - moss previously read this file: read lines 2-9",
        "⚠ File activity: /home/jeremy/jcode/src/parser.rs \u{2014} nearby lines \u{2014} moss previously read this file",
    ];
    for content in notices {
        let mut messages = vec![crate::tui::DisplayMessage::system(content)];
        super::normalize_swarm_delivery_messages(&mut messages);
        let message = &messages[0];
        assert_eq!(message.role, "swarm");
        assert_eq!(message.title.as_deref(), Some("File activity · moss"));
        let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&message.content)
            .expect("restored activity retains expandable details");
        assert!(!parsed.expanded);
        assert!(parsed.tldr.starts_with("…/jeremy/jcode/src/parser.rs · "));
        assert!(!parsed.tldr.contains("previously"));
        assert!(!parsed.tldr.contains("intent:"));
        assert_eq!(parsed.body, content);
        let normalized = message.content.clone();
        super::normalize_swarm_delivery_messages(&mut messages);
        assert_eq!(
            messages[0].content, normalized,
            "normalization is idempotent"
        );
    }
}

#[test]
fn file_activity_normalizer_preserves_user_prose_and_unrecognized_notices() {
    for content in [
        "⚠ File activity: file.rs - not a delivered file notice",
        "⚠ File activity: file.rs \u{2014} missing peer information",
        "A normal multiline\nstatus notice",
    ] {
        let mut messages = vec![crate::tui::DisplayMessage::system(content)];
        super::normalize_swarm_delivery_messages(&mut messages);
        assert_eq!(messages[0].role, "system");
        assert_eq!(messages[0].content, content);
    }
    let content = "⚠ File activity: file.rs - moss previously read this file";
    let mut message = crate::tui::DisplayMessage::system(content);
    message.role = "user".to_string();
    let mut messages = vec![message];
    super::normalize_swarm_delivery_messages(&mut messages);
    assert_eq!(messages[0].role, "user");
    assert_eq!(messages[0].content, content);
}

#[test]
fn file_activity_is_single_row_with_details_hidden_for_both_settings() {
    let notification = NotificationType::FileConflict {
        path: "/home/jeremy/jcode/src/parser.rs".to_string(),
        operation: "edited".to_string(),
        intent: Some("fix parser".to_string()),
        summary: Some("edited lines 2-9\n  and adjusted tests".to_string()),
        detail: Some("- old line\n+ new line".to_string()),
        added: Some(1),
        removed: Some(1),
    };
    let render = |compact| {
        let presentation = present_swarm_notification("moss", &notification, "raw notice", compact);
        let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&presentation.message)
            .expect("details remain collapsible");
        assert!(!parsed.tldr.contains('\n'));
        assert!(!parsed.expanded);
        assert!(parsed.body.contains("- old line"));
        let message = crate::tui::DisplayMessage::swarm(presentation.title, presentation.message);
        let lines =
            crate::tui::ui::render_swarm_message(&message, 60, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].width() <= 60);
        let text = lines[0]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert!(text.contains("+1 -1 · fix parser"), "{text}");
        assert!(!text.contains("old line"));
        assert!(!text.contains("parser.rs"));
        text
    };
    assert_eq!(render(false), render(true));
}

fn edit(sender: &str, path: &str, delta: (u64, u64), intent: &str) -> super::FileActivityEdit {
    super::FileActivityEdit::from_notification(
        sender,
        &NotificationType::FileConflict {
            path: path.to_string(),
            operation: "edited".to_string(),
            intent: Some(intent.to_string()),
            summary: Some("edited lines 323-348 (1 occurrence)".to_string()),
            detail: Some("323- old line\n323+ new line".to_string()),
            added: Some(delta.0),
            removed: Some(delta.1),
        },
    )
    .expect("file conflict")
}

fn collapsed(message: &crate::tui::DisplayMessage) -> (String, String) {
    let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&message.content)
        .expect("file activity is collapsible");
    assert!(!parsed.expanded);
    (parsed.tldr.to_string(), parsed.body.to_string())
}

#[test]
fn single_file_activity_shows_line_counts_and_intent_with_diff_behind_expand() {
    for compact in [false, true] {
        let presentation = present_swarm_notification(
            "moss",
            &NotificationType::FileConflict {
                path: "/home/jeremy/jcode/src/tool/communicate.rs".to_string(),
                operation: "edited".to_string(),
                intent: Some("wire swarm intent display".to_string()),
                summary: Some("edited lines 323-348 (1 occurrence)".to_string()),
                detail: Some("323- old line\n323+ new line".to_string()),
                added: Some(3),
                removed: Some(1),
            },
            "raw notice",
            compact,
        );
        assert_eq!(presentation.title, "File activity · moss");
        let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&presentation.message)
            .expect("file activity should be collapsible");
        assert_eq!(parsed.tldr, "+3 -1 · wire swarm intent display");
        assert!(parsed.body.contains("…/jcode/src/tool/communicate.rs"));
        assert!(parsed.body.contains("Intent: wire swarm intent display"));
        assert!(
            parsed
                .body
                .contains("```text\n323- old line\n323+ new line\n```")
        );
        assert_eq!(
            presentation.status_notice,
            "File activity · …/jcode/src/tool/communicate.rs"
        );
    }
}

#[test]
fn file_activity_without_counts_or_intent_falls_back_to_summary_and_path() {
    let edit = super::FileActivityEdit::from_notification(
        "moss",
        &NotificationType::FileConflict {
            path: "src/a.rs".to_string(),
            operation: "edited".to_string(),
            intent: None,
            summary: Some("edited lines 2-9".to_string()),
            detail: None,
            added: None,
            removed: None,
        },
    )
    .unwrap();
    let (tldr, _) = collapsed(&super::file_activity_stack_message(&[edit], false));
    assert_eq!(tldr, "Edited lines 2-9 · src/a.rs");
}

#[test]
fn stacked_file_activity_shows_only_agent_emojis_and_summed_line_counts() {
    let mut stack = Vec::new();
    super::stack_file_activity_edit(&mut stack, edit("moss", "src/a.rs", (3, 1), "first"));
    super::stack_file_activity_edit(&mut stack, edit("moss", "src/a.rs", (2, 0), "second"));
    // Same agent and file: still a single-agent row, counts summed.
    let message = super::file_activity_stack_message(&stack, false);
    assert_eq!(message.title.as_deref(), Some("File activity · moss"));
    assert_eq!(collapsed(&message).0, "+5 -1 · 2 edits · second");

    super::stack_file_activity_edit(&mut stack, edit("moss", "src/b.rs", (10, 4), "third"));
    super::stack_file_activity_edit(&mut stack, edit("fox", "src/a.rs", (1, 1), "fourth"));
    let message = super::file_activity_stack_message(&stack, false);
    assert_eq!(message.title.as_deref(), Some("File activity"));
    let (tldr, body) = collapsed(&message);
    assert_eq!(
        tldr,
        format!(
            "{} +15 -5 · 3 edits  {} +1 -1",
            crate::id::session_icon("moss"),
            crate::id::session_icon("fox")
        )
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
    );
    for hidden in ["third", "fourth", "src/a.rs", "src/b.rs", "moss", "fox"] {
        assert!(!tldr.contains(hidden), "{hidden} leaked into {tldr}");
        assert!(body.contains(hidden), "{hidden} missing from details");
    }
    let lines =
        crate::tui::ui::render_swarm_message(&message, 60, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].width() <= 60);
}

#[test]
fn consecutive_peer_edits_stack_into_one_transcript_row() {
    let mut app = crate::tui::app::tests::create_test_app();
    let before = app.display_messages.len();
    assert!(
        app.push_file_activity(edit("moss", "src/a.rs", (3, 1), "one"))
            .is_some()
    );
    assert!(
        app.push_file_activity(edit("fox", "src/b.rs", (2, 2), "two"))
            .is_none()
    );
    assert!(
        app.push_file_activity(edit("moss", "src/a.rs", (1, 0), "three"))
            .is_none()
    );
    assert_eq!(app.display_messages.len(), before + 1);
    let row = app.display_messages.last().unwrap().clone();
    assert_eq!(row.title.as_deref(), Some("File activity"));
    assert!(collapsed(&row).0.contains("+4 -1 · 2 edits"));

    // Anything else in the transcript ends the stack.
    app.push_display_message(crate::tui::DisplayMessage::system("unrelated"));
    assert!(
        app.push_file_activity(edit("moss", "src/a.rs", (9, 9), "four"))
            .is_some()
    );
    assert_eq!(app.display_messages.len(), before + 3);
    assert_eq!(
        collapsed(app.display_messages.last().unwrap()).0,
        "+9 -9 · four"
    );
}

#[test]
fn delivered_model_notice_restores_as_the_same_compact_row() {
    let single = "moss edited src/parser.rs +3-1 L2-9 overlap: fix parser";
    let mut message = crate::tui::DisplayMessage::system(single);
    message.role = "file_activity".to_string();
    let mut messages = vec![message];
    super::normalize_swarm_delivery_messages(&mut messages);
    assert_eq!(messages[0].role, "swarm");
    assert_eq!(messages[0].title.as_deref(), Some("File activity · moss"));
    assert_eq!(collapsed(&messages[0]).0, "+3 -1 · fix parser");

    let batch =
        "moss edited src/my parser.rs +3-1 x2: fix parser\nfox wrote src/lib.rs +10-0 earlier";
    for prose in [
        "moss edited the parser and it works",
        "Plan proposal received in swarm s1\nFrom: moss",
        "moss edited a.rs +3-1\nand then some prose",
    ] {
        assert!(
            super::parse_file_activity_notice(prose).is_none(),
            "{prose}"
        );
    }
    let stack = super::parse_file_activity_notice(batch).expect("batch notice parses");
    assert_eq!(stack.len(), 2);
    assert_eq!(stack[0].edits, 2);
    assert_eq!(stack[1].delta, Some((10, 0)));
    assert_eq!(stack[1].intent, None);
    let mut message = crate::tui::DisplayMessage::system(batch);
    message.role = "file_activity".to_string();
    let mut messages = vec![message];
    super::normalize_swarm_delivery_messages(&mut messages);
    assert_eq!(messages[0].title.as_deref(), Some("File activity"));
}
