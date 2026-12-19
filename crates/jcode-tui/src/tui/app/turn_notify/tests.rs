// Purpose: Check progress, dependency blockers, fallback text and terminal notification sequences.
// Invariants: Bound snippets and remove OSC terminators from untrusted notification text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_notify/tests.rs
// ├── crates/jcode-task-types/src/todo.rs
// └── crates/jcode-tui/src/tui/app/turn_notify.rs
use super::*;

fn todo(status: &str, blocked: bool) -> TodoItem {
    todo_named("x", status, &[]).tap(|t| {
        if blocked {
            t.blocked_by = vec!["other".to_string()];
        }
    })
}

fn todo_named(content: &str, status: &str, blocked_by: &[&str]) -> TodoItem {
    TodoItem {
        lane_after: None,
        lane_owner: None,
        content: content.to_string(),
        status: status.to_string(),
        priority: "medium".to_string(),
        id: content.to_string(),
        group: None,
        confidence: None,
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: blocked_by.iter().map(|s| s.to_string()).collect(),
        assigned_to: None,
        stage: None,
        details: None,
    }
}

trait Tap: Sized {
    fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }
}
impl Tap for TodoItem {}

#[test]
fn title_includes_session_and_compact_duration() {
    let n = build_turn_notification(Some("fox"), 754.0, &[], Some("All done."));
    assert_eq!(n.title, "jcode · fox · done in 12m 34s");
    assert_eq!(n.subtitle, None);
    assert_eq!(n.body, "All done.");
}

#[test]
fn subtitle_holds_progress_and_body_names_the_work() {
    let todos = vec![
        todo_named("wire up parser", "completed", &[]),
        todo_named("handle reconnect", "in_progress", &[]),
    ];
    let n = build_turn_notification(None, 200.0, &todos, Some("Fixed the parser bug."));
    assert_eq!(n.title, "jcode · done in 3m 20s");
    assert_eq!(n.subtitle.as_deref(), Some("1/2 todos"));
    // Names actual todo work, not the prose snippet.
    assert_eq!(n.body, "✓ wire up parser · → handle reconnect");
}

#[test]
fn body_names_blocker_and_its_dependency() {
    let todos = vec![
        todo_named("run migration", "pending", &[]),
        todo_named("deploy", "pending", &["run migration"]),
    ];
    let n = build_turn_notification(None, 200.0, &todos, None);
    assert_eq!(n.subtitle.as_deref(), Some("0/2 todos · 1 blocked"));
    assert_eq!(n.body, "⊘ deploy needs run migration");
}

#[test]
fn low_confidence_completion_is_flagged() {
    let mut done = todo_named("risky refactor", "completed", &[]);
    done.completion_confidence = Some(crate::todo::ConfidenceState::Speculative);
    let n = build_turn_notification(None, 200.0, &[done], None);
    assert_eq!(n.subtitle.as_deref(), Some("✓ all 1 todos"));
    assert_eq!(n.body, "✓ risky refactor (low conf: speculative)");
}

#[test]
fn all_complete_celebrated_in_subtitle() {
    let done = vec![
        todo_named("a", "completed", &[]),
        todo_named("b", "completed", &[]),
    ];
    let n = build_turn_notification(None, 200.0, &done, None);
    assert_eq!(n.subtitle.as_deref(), Some("✓ all 2 todos"));
    assert_eq!(n.body, "✓ b");
}

#[test]
fn snippet_used_when_no_todos() {
    let n = build_turn_notification(None, 200.0, &[], Some("Fixed the parser bug."));
    assert_eq!(n.subtitle, None);
    assert_eq!(n.body, "Fixed the parser bug.");
}

#[test]
fn snippet_skips_markdown_noise_and_truncates() {
    let text = "```rust\ncode\n```\n\n## **Results** are `good`\nmore detail";
    assert_eq!(summary_snippet(text), "code");

    let text = "\n\n- **Fixed** the `frobnicator`\nrest";
    assert_eq!(summary_snippet(text), "Fixed the frobnicator");

    let long = "a".repeat(300);
    let s = summary_snippet(&long);
    assert_eq!(s.chars().count(), SNIPPET_MAX_CHARS);
    assert!(s.ends_with('…'));
}

#[test]
fn empty_inputs_fall_back_to_minimal_body() {
    let n = build_turn_notification(None, 65.0, &[], None);
    assert_eq!(n.title, "jcode · done in 1m 5s");
    assert_eq!(n.subtitle, None);
    assert_eq!(n.body, "Turn finished");
}

#[test]
fn still_counts_blocked_in_subtitle() {
    let blocked = vec![todo("completed", false), todo("pending", true)];
    let n = build_turn_notification(None, 200.0, &blocked, None);
    assert_eq!(n.subtitle.as_deref(), Some("1/2 todos · 1 blocked"));
}

#[test]
fn duration_formats_hours() {
    assert_eq!(format_duration_compact(59.0), "59s");
    assert_eq!(format_duration_compact(60.0), "1m");
    assert_eq!(format_duration_compact(3600.0), "1h");
    assert_eq!(format_duration_compact(3725.0), "1h 2m");
}

#[test]
fn kitty_notification_is_one_completed_clickable_message() {
    let n = TurnNotification {
        title: "jcode · fox".to_string(),
        subtitle: Some("2/3 todos".to_string()),
        body: "Finished parser".to_string(),
    };
    assert_eq!(
        kitty_notification_sequence(&n, "session:fox/123"),
        "\x1b]99;i=jcode-turn-sessionfox123:d=0:e=1:p=title;amNvZGUgwrcgZm94\x1b\\\x1b]99;i=jcode-turn-sessionfox123:d=1:e=1:p=body:a=focus;Mi8zIHRvZG9zCkZpbmlzaGVkIHBhcnNlcg==\x1b\\"
    );
}

#[test]
fn terminal_notification_payload_strips_osc_terminators() {
    let n = TurnNotification {
        title: "unsafe\x1b] title".to_string(),
        subtitle: None,
        body: "body\x07text".to_string(),
    };
    let sequence = iterm_notification_sequence(&n);
    assert_eq!(sequence.matches('\x07').count(), 1);
    assert!(!sequence.contains("\x1b] title"));
}
