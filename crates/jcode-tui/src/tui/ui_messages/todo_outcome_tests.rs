// Purpose: Check intent, delivery and goal scores on todo cards.
// Invariants: Render through the same functions as the transcript and compare visible text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_outcome_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
use super::*;

#[test]
fn render_todos_message_shows_goal_scores_without_verbose_feedback() {
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        stage: None,
        details: None,
        id: "1".to_string(),
        content: "Render the card".to_string(),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        group: Some("todo rendering".to_string()),
        confidence: Some(crate::todo::ConfidenceState::Plausible),
        completion_confidence: None,
        waiting_reason: None,
        requires_user_auth: None,
        waiting_on: Vec::new(),
        confidence_history: vec![
            crate::todo::ConfidenceState::Plausible,
            crate::todo::ConfidenceState::Plausible,
        ],
        blocked_by: Vec::new(),
        assigned_to: None,
    }];
    let goals = vec![crate::todo::TodoGoal {
        group: Some("todo rendering".to_string()),
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Strong),
        feedback_loop: Some("Inspect a debug frame".to_string()),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
        delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
        ..Default::default()
    }];
    let plan = crate::todo::TodoPlan {
        user_intention: Some("Keep the agent aligned with the user's request".to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Clear),
        ..Default::default()
    };
    let msg = DisplayMessage::todos(
        serde_json::json!({ "todos": todos, "plan": plan, "goals": goals }).to_string(),
    );

    let plain = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("Closed feedback loop strong"), "{plain}");
    assert!(plain.contains("Delivery partially_delivered"), "{plain}");
    assert!(!plain.contains("Relevance representative"), "{plain}");
    assert!(!plain.contains("Coverage main_paths"), "{plain}");
    // Only the plan-level assessment renders above the groups.
    assert!(
        plain.contains("Intent clear: Keep the agent aligned"),
        "{plain}"
    );
    assert!(!plain.contains("Feedback ·"), "{plain}");
    assert!(!plain.contains("Inspect a debug frame"), "{plain}");
    assert!(plain.contains("● Render the card"), "{plain}");
    assert!(!plain.contains(" · plausible"), "{plain}");
    assert!(!plain.contains("(high)"), "{plain}");
}

#[test]
fn render_todos_message_shows_user_intention_when_understanding_is_unclear() {
    let long_text = "This deliberately long assessment detail should not consume several rows in a narrow terminal window";
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "1".to_string(),
        content: "Keep the task visible".to_string(),
        status: "in_progress".to_string(),
        priority: "high".to_string(),
        group: Some("responsive card".to_string()),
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
    }];
    let plan = crate::todo::TodoPlan {
        user_intention: Some(long_text.to_string()),
        understands_user_intent: Some(crate::todo::IntentUnderstanding::Partial),
        ..Default::default()
    };
    let goals = vec![crate::todo::TodoGoal {
        group: Some("responsive card".to_string()),
        feedback_loop: Some(long_text.to_string()),
        ..Default::default()
    }];
    let msg = DisplayMessage::todos(
        serde_json::json!({ "todos": todos, "plan": plan, "goals": goals }).to_string(),
    );

    let narrow = render_todos_message(&msg, 60, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();
    assert_eq!(
        narrow
            .iter()
            .filter(|line| line.contains("Intent partial:"))
            .count(),
        1
    );
    assert_eq!(
        narrow
            .iter()
            .filter(|line| line.contains("Feedback"))
            .count(),
        0,
        "verbose goal feedback should stay out of inline cards: {}",
        narrow.join("\n")
    );
    assert!(
        narrow
            .iter()
            .any(|line| line.contains("Keep the task visible")),
        "{}",
        narrow.join("\n")
    );

    let wide = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off)
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();
    assert!(
        wide.iter()
            .any(|line| line.contains("Intent partial: This deliberately long assessment detail")),
        "wide={wide:?}"
    );
    assert!(
        wide.iter().any(|line| line.contains('…')),
        "wide intent should remain on one ellipsized line: {wide:?}"
    );
    assert!(
        !narrow
            .iter()
            .any(|line| line.contains("narrow terminal window")),
        "narrow={narrow:?}"
    );
    assert!(
        narrow.iter().any(|line| line.contains('…')),
        "narrow intent should be ellipsized: {narrow:?}"
    );
}

#[test]
fn render_todos_message_color_codes_every_intent_state() {
    let cases = [
        (
            crate::todo::IntentUnderstanding::Uncertain,
            todo_failure_color(),
        ),
        (
            crate::todo::IntentUnderstanding::Partial,
            todo_warning_color(),
        ),
        (crate::todo::IntentUnderstanding::Clear, todo_score_color()),
    ];

    for (state, expected_color) in cases {
        let state_text = state.as_str().to_string();
        let msg = DisplayMessage::todos(
            serde_json::json!({
                "todos": [],
                "plan": {
                    "user_intention": "Keep intent visible",
                    "understands_user_intent": state,
                },
                "goals": [],
            })
            .to_string(),
        );
        let lines = render_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
        let rendered_color = lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .find(|span| span.content.as_ref() == state_text)
            .and_then(|span| span.style.fg);

        assert_eq!(
            rendered_color,
            Some(expected_color),
            "intent state {state_text} should keep its semantic color in the todo renderer"
        );
    }
}

#[test]
fn render_todos_message_shows_delivery_state_under_intent() {
    let msg = DisplayMessage::todos(
        serde_json::json!({
            "todos": [{
                "id": "1",
                "content": "Ship delivery state",
                "status": "in_progress",
                "priority": "high",
                "group": "ui"
            }],
            "plan": {
                "user_intention": "Show delivery state under intent",
                "understands_user_intent": "clear",
            },
            "goals": [
                {"group": "ui", "delivery_state": "delivered", "verification_state": "checked_in_isolation"},
                {"group": "tests", "delivery_state": "partially_delivered", "verification_state": "checked_end_to_end"}
            ],
        })
        .to_string(),
    );
    let lines = render_todos_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let text_lines: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect();
    let intent_idx = text_lines
        .iter()
        .position(|line| line.contains("Intent clear: Show delivery state under intent"))
        .expect("intent line should render");
    assert!(
        text_lines
            .get(intent_idx + 1)
            .is_some_and(|line| line.contains("Delivery partially_delivered")),
        "delivery state should render immediately under intent (using lowest goal state): {text_lines:?}"
    );
    assert!(!text_lines.iter().any(|line| line.contains("Verification")));
    let pinned = render_pinned_todos_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let pinned = pinned
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(pinned.contains("Delivery partially_delivered"), "{pinned}");
    assert!(!pinned.contains("Verification"), "{pinned}");
    for narrow in [16u16, 20, 28] {
        let narrow_lines = render_todos_message(&msg, narrow, crate::config::DiffDisplayMode::Off);
        for line in &narrow_lines {
            assert!(
                line.width() <= narrow as usize,
                "row exceeded width {narrow}: {:?}",
                line
            );
        }
    }
}

#[test]
fn render_todos_message_collapses_passing_quality_gates() {
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "1".to_string(),
        content: "Verify the result".to_string(),
        status: "completed".to_string(),
        priority: "high".to_string(),
        group: Some("quality".to_string()),
        confidence: None,
        completion_confidence: Some(crate::todo::ConfidenceState::Validated),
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
        group: Some("quality".to_string()),
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Closed),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::AcceptanceAligned),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::EdgeAndIntegrationPaths),
        feedback_loop_traceability: Some(crate::todo::FeedbackLoopTraceability::Complete),
        delivery_state: Some(crate::todo::DeliveryState::Delivered),
        ..Default::default()
    }];
    let msg =
        DisplayMessage::todos(serde_json::json!({ "todos": todos, "goals": goals }).to_string());
    // The detailed pinned view still exposes assessments. Finished transcript
    // cards deliberately hide all prose, including passing quality summaries.
    let lines = render_pinned_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("✓ All quality gates passing"), "{plain}");
    assert!(plain.contains("Delivery delivered"), "{plain}");
    assert!(!plain.contains("Closed feedback loop closed"), "{plain}");
    assert!(!plain.contains("Relevance acceptance_aligned"), "{plain}");
    assert!(
        !plain.contains("Coverage edge_and_integration_paths"),
        "{plain}"
    );
    let passing = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .find(|span| span.content.as_ref() == "✓ All quality gates passing")
        .and_then(|span| span.style.fg);
    assert_eq!(passing, Some(todo_score_color()));
}

#[test]
fn pinned_completed_todos_color_delivery_independently_of_verification() {
    for (delivery, expected) in [
        ("undelivered", todo_failure_color()),
        ("partially_delivered", todo_warning_color()),
        ("delivered", todo_score_color()),
    ] {
        let msg = DisplayMessage::todos(serde_json::json!({
            "todos": [{"id": "1", "content": "Finish task", "status": "completed", "priority": "high"}],
            "goals": [{"delivery_state": delivery, "verification_state": "checked_end_to_end"}],
        }).to_string());
        let lines = render_pinned_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
        let color = |value: &str| {
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .find(|s| s.content.as_ref() == value)
                .and_then(|s| s.style.fg)
        };
        assert_eq!(color(delivery), Some(expected));
        assert_eq!(color("checked_end_to_end"), None);
    }
}

#[test]
fn render_todos_message_wraps_goal_scores_at_narrow_widths() {
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "1".to_string(),
        content: "Render the card".to_string(),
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
        delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
        ..Default::default()
    }];
    let msg =
        DisplayMessage::todos(serde_json::json!({ "todos": todos, "goals": goals }).to_string());

    let lines = render_todos_message(&msg, 40, crate::config::DiffDisplayMode::Off);
    let plain = lines
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");

    assert!(plain.contains("Closed feedback loop strong"), "{plain}");
    assert!(plain.contains("Delivery partially_delivered"), "{plain}");
    assert!(
        lines.iter().all(|line| line.width() <= 38),
        "card exceeded its 38-column content budget: {plain}"
    );
}

#[test]
fn render_todos_message_packs_multiple_goal_gates_per_row() {
    let todos = vec![crate::todo::TodoItem {
        lane_after: None,
        lane_owner: None,
        id: "1".to_string(),
        content: "Render the card".to_string(),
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
        closed_feedback_loop: Some(crate::todo::FeedbackLoopState::Usable),
        feedback_loop_relevance: Some(crate::todo::FeedbackLoopRelevance::Representative),
        feedback_loop_coverage: Some(crate::todo::FeedbackLoopCoverage::MainPaths),
        delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
        ..Default::default()
    }];
    let msg =
        DisplayMessage::todos(serde_json::json!({ "todos": todos, "goals": goals }).to_string());

    let lines = render_todos_message(&msg, 80, crate::config::DiffDisplayMode::Off);
    let rendered: Vec<String> = lines.iter().map(extract_line_text).collect();
    let gate_rows: Vec<&String> = rendered
        .iter()
        .filter(|line| {
            ["Closed feedback loop", "Relevance", "Coverage", "Delivery"]
                .iter()
                .any(|label| line.contains(label))
        })
        .collect();
    assert!(
        gate_rows.len() < 4,
        "gates should share rows instead of one per line: {rendered:#?}"
    );
    assert!(
        gate_rows.iter().any(|line| line.contains(" · ")),
        "{rendered:#?}"
    );
    assert!(lines.iter().all(|line| line.width() <= 78), "{rendered:#?}");
}
