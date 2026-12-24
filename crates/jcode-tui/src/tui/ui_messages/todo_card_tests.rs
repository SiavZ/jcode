// Purpose: Check the todo card frame, colors, lanes and fallbacks.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_card_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
use super::*;

#[test]
fn render_todos_message_shows_grouped_card_with_status_glyphs() {
    fn todo(id: &str, content: &str, status: &str, group: Option<&str>) -> crate::todo::TodoItem {
        crate::todo::TodoItem {
            lane_after: None,
            lane_owner: None,
            id: id.to_string(),
            content: content.to_string(),
            status: status.to_string(),
            priority: "high".to_string(),
            group: group.map(str::to_string),
            confidence: Some(crate::todo::ConfidenceState::Plausible),
            completion_confidence: (status == "completed")
                .then_some(crate::todo::ConfidenceState::Plausible),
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

    let todos = vec![
        todo("1", "Wire the hotkey", "completed", Some("todo card")),
        todo("2", "Render the card", "in_progress", Some("todo card")),
        todo("3", "Unrelated cleanup", "pending", None),
    ];
    let msg = DisplayMessage::todos(
        serde_json::json!({
            "todos": todos,
            "plan": {
                "user_intention": "Keep overall progress visible",
                "understands_user_intent": "clear"
            }
        })
        .to_string(),
    );

    let lines = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let intent_row = lines
        .iter()
        .position(|line| extract_line_text(line).contains("Keep overall progress visible"))
        .unwrap();
    assert_eq!(
        extract_line_text(&lines[intent_row + 1])
            .trim()
            .trim_matches('│')
            .trim(),
        "●●○"
    );
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("todo card"), "{plain}");
    assert!(plain.contains("other"), "{plain}");
    let todo_card_header = lines
        .iter()
        .map(extract_line_text)
        .find(|line| line.contains("todo card"))
        .unwrap();
    assert_eq!(todo_card_header.matches('●').count(), 2, "{plain}");
    assert_eq!(todo_card_header.matches('○').count(), 0, "{plain}");
    let other_header = lines
        .iter()
        .map(extract_line_text)
        .find(|line| line.contains("other"))
        .unwrap();
    assert_eq!(other_header.matches('○').count(), 1, "{plain}");
    assert!(plain.contains("✓ Wire the hotkey"), "{plain}");
    assert!(plain.contains("● Render the card"), "{plain}");
    assert!(plain.contains("○ Unrelated cleanup"), "{plain}");
    // Confidence remains metadata rather than a visible item suffix.
    assert!(!plain.contains("plausible"), "{plain}");
    // Priority remains metadata and is not repeated in the visible item label.
    assert!(!plain.contains("(high)"), "{plain}");
    assert!(
        plain.contains("Todos 1/3") && plain.contains('╰'),
        "{plain}"
    );
}

#[test]
fn render_todos_message_uses_readable_semantic_colors() {
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "1".to_string(),
        content: "Tune the palette".to_string(),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        group: Some("todo rendering".to_string()),
        confidence: Some(crate::todo::ConfidenceState::Plausible),
        completion_confidence: None,
        confidence_history: Vec::new(),
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
        stage: None,
        details: None,
    }];
    let goals = vec![crate::todo::TodoGoal {
        group: Some("todo rendering".to_string()),
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
        feedback_loop: None,
        ..Default::default()
    }];
    let plan = crate::todo::TodoPlan {
        user_intention: Some("Readable metadata".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Clear),
        ..Default::default()
    };
    let msg = DisplayMessage::todos(
        serde_json::json!({ "todos": todos, "plan": plan, "goals": goals }).to_string(),
    );
    let lines = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let color_for = |text: &str| {
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .find(|span| span.content.as_ref() == text)
            .and_then(|span| span.style.fg)
    };

    assert_eq!(color_for("todo rendering"), Some(todo_group_color()));
    assert_eq!(color_for("clear"), Some(todo_score_color()));
    assert_eq!(color_for("Readable metadata"), Some(todo_meta_color()));
    assert_eq!(color_for("● "), Some(asap_color()));
    assert_eq!(color_for(" (high)"), None);
    assert_eq!(color_for(" · plausible"), None);
    assert_eq!(color_for("strong"), Some(todo_warning_color()));
    assert_eq!(color_for("missing"), Some(todo_failure_color()));
    assert_ne!(todo_meta_color(), dim_color());
}

#[test]
fn finished_chat_todo_cards_show_lane_names_and_dots_without_changing_saved_data() {
    use unicode_width::UnicodeWidthStr;
    for staged in [false, true] {
        let todos = serde_json::json!([
            {"id":"done", "content":"Finished title 🦀", "details":"Long description", "priority":"high",
             "status":"completed", "group":"Implementation", "stage":if staged { Some(1) } else { None }},
            {"id":"cancel", "content":"Cancelled title", "status":"cancelled", "priority":"medium",
             "group":"Validation", "stage":if staged { Some(2) } else { None }}
        ]);
        for legacy in [false, true] {
            let content = if legacy {
                todos.to_string()
            } else {
                serde_json::json!({"todos":todos,
                    "plan":{"user_intention":"Verbose intention", "understands_user_intent":"clear"},
                    "goals":[{"closed_feedback_loop":"strong", "feedback_loop":"Verbose evidence"}]
                }).to_string()
            };
            let msg = DisplayMessage::todos(content.clone());
            let lines = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
            assert_eq!(lines.len(), 4);
            assert_eq!(
                extract_line_text(&lines[1]).trim().trim_matches('│').trim(),
                "✓ Implementation  ●"
            );
            assert_eq!(
                extract_line_text(&lines[2]).trim().trim_matches('│').trim(),
                "○ Validation      ○"
            );
            for width in 0..110 {
                let lines = render_todos_message(&msg, width, crate::config::DiffDisplayMode::Off);

                assert!(
                    lines
                        .iter()
                        .all(|line| extract_line_text(line).width() <= width as usize),
                    "width={width}"
                );
            }
            assert_eq!(msg.content, content);
            let pinned =
                render_pinned_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off)
                    .iter()
                    .map(extract_line_text)
                    .collect::<Vec<_>>()
                    .join("\n");
            assert!(pinned.contains("Finished title"), "{pinned}");
        }
    }
}

#[test]
fn unfinished_chat_todo_cards_retain_item_titles() {
    for status in ["pending", "in_progress", "blocked"] {
        let msg = DisplayMessage::todos(
            serde_json::json!({"todos":[
                {"id":"done", "content":"Finished title", "status":"completed", "priority":"high"},
                {"id":"open", "content":"Unfinished title", "status":status, "priority":"medium"}
            ]})
            .to_string(),
        );
        let text = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off)
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Finished title") && text.contains("Unfinished title"),
            "{text}"
        );
    }
}

#[test]
fn render_todos_message_hides_item_confidence_transitions() {
    let todo: crate::todo::TodoItem = serde_json::from_value(serde_json::json!({
        "id": "hidden-confidence", "content": "Completed task", "status": "completed",
        "priority": "high", "confidence": "validated", "completion_confidence": "verified"
    }))
    .unwrap();
    let msg = DisplayMessage::todos(serde_json::json!({"todos": [todo]}).to_string());
    for width in [20, 40, 80] {
        let text = render_todos_message(&msg, width, crate::config::DiffDisplayMode::Off)
            .iter()
            .map(extract_line_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.lines()
                .any(|line| line.trim().trim_matches('│').trim() == "●"),
            "{text}"
        );
        assert!(
            !text.contains("validated") && !text.contains("verified") && !text.contains('→'),
            "{text}"
        );
    }
}

#[test]
fn render_todos_message_empty_list_shows_placeholder() {
    let msg = DisplayMessage::todos("[]");
    let plain = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plain.contains("No tasks yet"), "{plain}");
}

#[test]
fn render_todos_message_bad_payload_falls_back_to_system() {
    let msg = DisplayMessage::todos("not json");
    let lines = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    assert!(!lines.is_empty());
}

#[test]
fn render_todos_message_restores_frame_and_counts() {
    let todos = vec![
        crate::todo::TodoItem {
            id: "1".to_string(),
            content: "boxed done".to_string(),
            status: "completed".to_string(),
            priority: "high".to_string(),
            group: None,
            confidence: None,
            completion_confidence: None,
            confidence_history: Vec::new(),
            blocked_by: Vec::new(),
            assigned_to: None,
            ..Default::default()
        },
        crate::todo::TodoItem {
            id: "2".to_string(),
            content: "boxed pending".to_string(),
            status: "pending".to_string(),
            priority: "high".to_string(),
            group: None,
            confidence: None,
            completion_confidence: None,
            confidence_history: Vec::new(),
            blocked_by: Vec::new(),
            assigned_to: None,
            ..Default::default()
        },
    ];
    let msg = DisplayMessage::todos(serde_json::to_string(&todos).unwrap());
    let rows: Vec<String> = render_todos_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect();
    let plain = rows.join("\n");
    assert_eq!(rows.len(), 5, "{plain}");
    assert!(
        rows[0].contains("Todos 1/2") && rows[0].contains('╭'),
        "{plain}"
    );
    assert!(rows.last().unwrap().contains('╰'), "{plain}");
    assert!(plain.contains("✓ boxed done"), "{plain}");
    assert!(plain.contains("boxed pending"), "{plain}");
    assert!(
        rows.iter()
            .all(|r| unicode_width::UnicodeWidthStr::width(r.as_str()) <= 80)
    );
}

#[test]
fn todo_count_accepts_saved_completion_aliases() {
    let payload = r#"{"todos":[
        {"id":"a","content":"old","status":"finished","priority":"high"},
        {"id":"b","content":"new","status":"completed","priority":"high"},
        {"id":"c","content":"next","status":"pending","priority":"high"}
    ]}"#;
    assert_eq!(todo_payload_counts(payload), Some((2, 3)));
}

#[test]
fn todo_card_draws_saved_completion_aliases_as_completed() {
    let msg = DisplayMessage::todos(
        r#"[{"id":"a","content":"old","status":"finished","priority":"high"},
            {"id":"b","content":"next","status":"pending","priority":"high"}]"#,
    );
    let plain = render_todos_message(&msg, 80, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(plain.contains("Todos 1/2"), "{plain}");
    assert!(plain.contains("✓ old"), "{plain}");
    assert!(plain.contains("●○"), "{plain}");
}
