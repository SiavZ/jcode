// Purpose: Check blocker, waiting and background dependency rows.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_dependency_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages/item_rows.rs
use super::*;

#[test]
fn background_dependency_todo_card_clock_and_progress_are_width_safe() {
    use unicode_width::UnicodeWidthStr;
    let todo = crate::todo::TodoItem {
        id: "wait".into(),
        content: "等待 build 🦀 with a long task title".into(),
        status: "pending".into(),
        waiting_on: vec!["build-task".into(), "test-task".into()],
        ..Default::default()
    };
    let tasks = vec![
        TodoCardBackgroundTask {
            task_id: "build-task".into(),
            label: "构建 🦀".into(),
            percent: Some(40.0),
        },
        TodoCardBackgroundTask {
            task_id: "test-task".into(),
            label: "tests".into(),
            percent: Some(75.0),
        },
    ];
    let wide = render_todo_item_line_with_background(&todo, &[], &tasks, "", 160);
    let text = extract_line_text(&wide);
    assert!(text.contains("◷"), "{text}");
    assert!(!text.contains('○'), "{text}");
    assert!(text.contains("构建 🦀") && text.contains("tests"), "{text}");
    assert!(text.contains('▰') && text.contains('▱'), "{text}");
    assert!(text.find("等待").unwrap() < text.find("构建").unwrap());
    for width in 0..160 {
        let line = render_todo_item_line_with_background(&todo, &[], &tasks, "", width);
        assert!(extract_line_text(&line).width() <= width, "width={width}");
    }
    // A terminal or unknown reference is absent from the live snapshot.
    let resolved = extract_line_text(&render_todo_item_line_with_background(
        &todo,
        &[],
        &[],
        "",
        80,
    ));
    assert!(!resolved.contains("◷") && !resolved.contains('%'));
    assert!(resolved.contains('○'));
    for status in ["completed", "cancelled"] {
        let mut done = todo.clone();
        done.status = status.into();
        let text = extract_line_text(&render_todo_item_line_with_background(
            &done,
            &[],
            &tasks,
            "",
            80,
        ));
        assert!(!text.contains("◷") && !text.contains('%'));
    }
}

#[test]
fn complete_blocker_row_precedes_background_clock_and_preserves_reason() {
    let mut todo = crate::todo::TodoItem {
        id: "user".into(),
        content: "Connect account".into(),
        status: "in_progress".into(),
        waiting_on: vec!["build".into()],
        requires_user_auth: Some(crate::todo::TodoUserAuth {
            reason: "Only you can authorize\nthis account ✋".into(),
        }),
        ..Default::default()
    };
    let tasks = [TodoCardBackgroundTask {
        task_id: "build".into(),
        label: "Build".into(),
        percent: Some(50.0),
    }];
    let wide = render_todo_item_line_with_background(&todo, &[], &tasks, "", 240).to_string();
    assert!(wide.contains("✋"));
    assert!(!wide.contains("Only you can authorize"));
    assert!(!wide.contains('◷'));
    assert!(!wide.contains('\n'));
    for width in 0..140 {
        let row = render_todo_item_line_with_background(&todo, &[], &tasks, "", width);
        assert!(row.width() <= width, "{width}: {row:?}");
    }
    todo.requires_user_auth = None;
    assert!(
        render_todo_item_line_with_background(&todo, &[], &tasks, "", 240)
            .to_string()
            .contains('◷')
    );
    todo.waiting_on.clear();
    assert!(
        !render_todo_card_item_line(&todo, "", 240)
            .to_string()
            .contains("Needs your login")
    );
    for status in ["completed", "cancelled"] {
        todo.status = status.into();
        todo.requires_user_auth = Some(crate::todo::TodoUserAuth {
            reason: "Only you".into(),
        });
        assert!(
            !render_todo_card_item_line(&todo, "", 240)
                .to_string()
                .contains("✋")
        );
    }
}

#[test]
fn user_auth_detail_names_the_authorization_and_flattens_the_reason() {
    let todo = crate::todo::TodoItem {
        requires_user_auth: Some(crate::todo::TodoUserAuth {
            reason: "Log in to the\ndeploy dashboard".into(),
        }),
        ..Default::default()
    };
    assert_eq!(
        todo_complete_blocker_detail(&todo),
        "Needs your login: Log in to the deploy dashboard"
    );
}

#[test]
fn waiting_todo_row_shows_its_reason_and_never_wraps() {
    let mut todo = crate::todo::TodoItem {
        content: "Acceptance".into(),
        status: "pending".into(),
        waiting_on: vec!["bench".into()],
        waiting_reason: Some("Benchmark rerun in progress".into()),
        ..Default::default()
    };
    let wide = extract_line_text(&render_todo_item_line_with_background(
        &todo,
        &[],
        &[],
        "",
        160,
    ));
    assert!(
        wide.contains("waiting: Benchmark rerun in progress"),
        "{wide}"
    );
    assert!(!wide.contains('⊘') && !wide.contains("blocked"), "{wide}");
    for width in 0..160 {
        let line = render_todo_item_line_with_background(&todo, &[], &[], "", width);
        assert!(extract_line_text(&line).width() <= width);
    }
    // The reason belongs to the wait: no IDs or a finished todo, no note.
    for (ids, status) in [
        (vec![], "pending"),
        (vec!["bench".to_string()], "completed"),
    ] {
        todo.waiting_on = ids;
        todo.status = status.into();
        let text = extract_line_text(&render_todo_item_line_with_background(
            &todo,
            &[],
            &[],
            "",
            160,
        ));
        assert!(!text.contains("waiting:"), "{text}");
    }
}

#[test]
fn background_dependency_indeterminate_progress_is_not_fabricated() {
    let todo = crate::todo::TodoItem {
        waiting_on: vec!["task".into()],
        status: "in_progress".into(),
        content: "Wait for task".into(),
        ..Default::default()
    };
    let tasks = vec![TodoCardBackgroundTask {
        task_id: "task".into(),
        label: "build".into(),
        percent: None,
    }];
    let text = extract_line_text(&render_todo_item_line_with_background(
        &todo,
        &[],
        &tasks,
        "",
        80,
    ));
    assert!(text.contains("◷") && text.contains("running"));
    assert!(!text.contains('%'));
}

#[test]
fn background_dependency_clock_and_progress_render_in_flat_and_stage_cards() {
    use unicode_width::UnicodeWidthStr;
    for stage in [None, Some(1)] {
        let todo = crate::todo::TodoItem {
            id: "wait".into(),
            content: "Await build".into(),
            status: "in_progress".into(),
            stage,
            group: stage.map(|_| "compile".into()),
            waiting_on: vec!["task".into()],
            ..Default::default()
        };
        let message = DisplayMessage::todos(serde_json::json!({
            "todos": [todo], "background_tasks": [{"task_id":"task", "label":"build", "percent":40.0}]
        }).to_string());
        let lines = render_todos_message(&message, 100, crate::config::DiffDisplayMode::Off);
        let text = lines
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("◷") && text.contains("build") && text.contains('%'),
            "{text}"
        );
        for width in 20..100 {
            for line in render_todos_message(&message, width, crate::config::DiffDisplayMode::Off) {
                assert!(
                    extract_line_text(&line).width() <= width as usize,
                    "width={width}: {}",
                    extract_line_text(&line)
                );
            }
        }
    }
}
