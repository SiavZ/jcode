// Purpose: Check the summary, change lines and width limits of todo updates.
// Invariants: Compare rendered text, not internal state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_changes/tests.rs
// ├── crates/jcode-base/src/todo.rs
// └── crates/jcode-tui/src/tui/ui_todo_changes.rs
use super::*;

#[test]
fn complete_blocker_changes_are_visible_and_width_safe() {
    let before = todo("1", "Connect", "pending");
    let mut after = before.clone();
    after.requires_user_auth = Some(crate::todo::TodoUserAuth {
        reason: "Only the owner can approve".into(),
    });
    let lines =
        render_todo_change_lines(Some(std::slice::from_ref(&before)), &[after.clone()], 200);
    let text = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("✋ Needs your login: Only the owner can approve"));
    assert!(text.contains("Only the owner can approve"));
    for width in 0..100 {
        assert!(
            render_todo_change_lines(Some(std::slice::from_ref(&before)), &[after.clone()], width)
                .iter()
                .all(|line| line.width() <= usize::from(width))
        );
    }
    assert!(render_todo_change_lines(Some(&[after.clone()]), &[after.clone()], 200).is_empty());
    let cleared = render_todo_change_lines(Some(&[after.clone()]), &[before], 200);
    assert!(!cleared.is_empty());
    assert!(!cleared.iter().any(|line| line.to_string().contains('✋')));
    after.status = "completed".into();
    assert!(
        !render_todo_change_lines(None, &[after], 200)
            .iter()
            .any(|line| line.to_string().contains('✋'))
    );
}

fn parse(input: serde_json::Value) -> Option<Vec<TodoItem>> {
    todos_from_tool_input(&ToolCall {
        input,
        ..Default::default()
    })
}

#[test]
fn nested_input_inherits_parents_and_preserves_order() {
    let item = |id: &str| serde_json::to_value(todo(id, id, "pending")).unwrap();
    let parsed = parse(serde_json::json!({"phases": [
        {"phase": 1, "lanes": [
            {"lane": "  parser  ", "items": [item("a"), item("b")]},
            {"lane": "tests", "items": [item("c")]}
        ]},
        {"phase": 2, "lanes": [{"lane": "ship", "after": ["a"], "items": [item("d")]}]}
    ]}))
    .unwrap();
    assert_eq!(
        parsed.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["a", "b", "c", "d"]
    );
    assert_eq!(
        parsed.iter().map(|t| t.stage).collect::<Vec<_>>(),
        [Some(1), Some(1), Some(1), Some(2)]
    );
    assert_eq!(parsed[3].lane_after, Some(vec!["a".to_string()]));
    assert!(parsed[..3].iter().all(|todo| todo.lane_after.is_none()));
    assert_eq!(
        parsed
            .iter()
            .map(|t| t.group.as_deref())
            .collect::<Vec<_>>(),
        [Some("parser"), Some("parser"), Some("tests"), Some("ship")]
    );
}

#[test]
fn legacy_input_remains_compatible_with_nested_deltas() {
    let mut original = todo("a", "Task", "pending");
    original.stage = Some(1);
    original.group = Some("work".into());
    let previous = parse(serde_json::json!({"todos": [original]})).unwrap();
    let next = parse(serde_json::json!({"phases": [{"phase": 1, "lanes": [
        {"lane": "work", "items": [todo("a", "Task", "completed")]}
    ]}]}))
    .unwrap();
    assert_eq!(previous[0].stage, next[0].stage);
    assert_eq!(previous[0].group, next[0].group);
    let diff = compute_diff(Some(&previous), &next);
    assert_eq!(diff.to_completed, 1);
    assert_eq!(diff.added, 0);
    assert_eq!(diff.removed, 0);
}

#[test]
fn malformed_nested_input_is_not_a_write() {
    for input in [
        serde_json::json!({"phases": {}}),
        serde_json::json!({"phases": [null]}),
        serde_json::json!({"phases": [{"phase": 1}]}),
        serde_json::json!({"phases": [{"phase": 0, "lanes": []}]}),
        serde_json::json!({"phases": [{"phase": 1, "lanes": []}]}),
        serde_json::json!({"phases": [{"phase": 1, "lanes": [{"lane": "work", "items": []}]}]}),
        serde_json::json!({"phases": [{"phase": 1, "lanes": [{"lane": "  ", "items": [todo("a", "Task", "pending")]}]}]}),
        serde_json::json!({"phases": [{"phase": 1, "lanes": [{"lane": 5, "items": []}]}]}),
        serde_json::json!({"phases": [{"phase": 1, "lanes": [{"lane": "work", "items": [null]}]}]}),
    ] {
        assert!(parse(input).is_none());
    }
}

#[test]
fn read_calls_and_empty_writes_remain_distinct() {
    assert!(parse(serde_json::json!({})).is_none());
    assert!(parse(serde_json::json!({"phases": null, "todos": null})).is_none());
    assert_eq!(parse(serde_json::json!({"phases": []})), Some(vec![]));
    assert_eq!(parse(serde_json::json!({"todos": []})), Some(vec![]));
}

fn todo(id: &str, content: &str, status: &str) -> TodoItem {
    TodoItem {
        id: id.to_string(),
        content: content.to_string(),
        status: status.to_string(),
        priority: "medium".to_string(),
        group: None,
        lane_after: None,
        lane_owner: None,
        confidence: None,
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    }
}

#[test]
fn first_write_is_substantive_and_counts_all_added() {
    let next = vec![todo("1", "A", "pending"), todo("2", "B", "in_progress")];
    let diff = compute_diff(None, &next);
    assert!(diff.is_first);
    assert!(diff.is_substantive());
    assert_eq!(diff.added, 2);
    assert_eq!(diff.changes.len(), 2);
}

#[test]
fn single_status_flip_is_form_a() {
    let prev = vec![todo("1", "A", "pending"), todo("2", "B", "pending")];
    let next = vec![todo("1", "A", "in_progress"), todo("2", "B", "pending")];
    let diff = compute_diff(Some(&prev), &next);
    assert!(!diff.is_substantive());
    assert_eq!(diff.status_changes, 1);
    assert_eq!(diff.to_in_progress, 1);
    let lines = render_todo_change_lines(Some(&prev), &next, 80);
    assert_eq!(lines.len(), 1, "form A should be a single line");
}

#[test]
fn two_status_changes_is_form_b() {
    let prev = vec![todo("1", "A", "pending"), todo("2", "B", "in_progress")];
    let next = vec![todo("1", "A", "in_progress"), todo("2", "B", "completed")];
    let diff = compute_diff(Some(&prev), &next);
    assert!(diff.is_substantive());
    let lines = render_todo_change_lines(Some(&prev), &next, 80);
    // header + 2 item lines
    assert_eq!(lines.len(), 3);
}

#[test]
fn add_and_remove_detected() {
    let prev = vec![todo("1", "A", "pending"), todo("2", "B", "pending")];
    let next = vec![todo("1", "A", "pending"), todo("3", "C", "pending")];
    let diff = compute_diff(Some(&prev), &next);
    assert_eq!(diff.added, 1);
    assert_eq!(diff.removed, 1);
    assert!(diff.is_substantive());
}

#[test]
fn no_change_yields_no_lines() {
    let prev = vec![todo("1", "A", "pending")];
    let next = vec![todo("1", "A", "pending")];
    let lines = render_todo_change_lines(Some(&prev), &next, 80);
    assert!(lines.is_empty());
}

#[test]
fn content_edit_is_form_a() {
    let prev = vec![todo("1", "A", "pending")];
    let next = vec![todo("1", "A edited", "pending")];
    let diff = compute_diff(Some(&prev), &next);
    assert_eq!(diff.edited, 1);
    assert!(!diff.is_substantive());
    let lines = render_todo_change_lines(Some(&prev), &next, 80);
    assert_eq!(lines.len(), 1);
}

#[test]
fn clearing_a_login_blocker_is_an_edit_not_a_status_change() {
    for status in ["pending", "in_progress"] {
        let next = todo("1", "A", status);
        let mut prev = next.clone();
        prev.requires_user_auth = Some(crate::todo::TodoUserAuth {
            reason: "Only the owner can approve".into(),
        });
        let diff = compute_diff(Some(&[prev]), &[next]);
        assert_eq!(diff.edited, 1, "{status}");
        assert_eq!(
            (diff.status_changes, diff.reopened, diff.to_in_progress),
            (0, 0, 0),
            "{status}"
        );
        assert_eq!(diff.changes.len(), 1, "{status}");
    }
}

#[test]
fn becoming_blocked_or_unblocked_is_shown() {
    let free = todo("1", "A", "pending");
    let mut blocked = free.clone();
    blocked.blocked_by = vec!["2".into()];
    for (prev, next, icon) in [(&free, &blocked, true), (&blocked, &free, false)] {
        let lines = render_todo_change_lines(
            Some(std::slice::from_ref(prev)),
            std::slice::from_ref(next),
            80,
        );
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].to_string().contains('⊘'), icon);
    }
}

#[test]
fn change_block_caps_at_max_lines() {
    let next: Vec<TodoItem> = (0..10)
        .map(|i| todo(&i.to_string(), &format!("item {i}"), "pending"))
        .collect();
    let lines = render_todo_change_lines(None, &next, 80);
    // header + MAX_CHANGE_LINES items + "+N more"
    assert_eq!(lines.len(), 1 + MAX_CHANGE_LINES + 1);
}
