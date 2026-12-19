// Purpose: Check stringified todos, items and plans, status synonyms, confidence coercion, goal delivery state requirements and legacy plan keys.
// Invariants: Unknown statuses and goals without a delivery state are rejected while legacy alignment keys load and serialize under the new name.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests/parsing.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/todo.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn accepts_stringified_todos_array() {
    let input = json!({
        "todos": "[{\"content\":\"a\",\"status\":\"pending\",\"priority\":\"high\",\"id\":\"1\",\"confidence\":\"plausible\"}]"
    });
    let parsed = parse(input).expect("stringified todos array should parse");
    let todos = parsed.todos.expect("todos present");
    assert_eq!(todos.len(), 1);
    assert_eq!(todos[0].content, "a");
    assert_eq!(
        todos[0].confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
}

#[test]
fn accepts_stringified_todo_items_and_string_confidence() {
    let input = json!({
        "todos": [
            "{\"content\":\"b\",\"status\":\"completed\",\"priority\":\"low\",\"id\":\"2\",\"confidence\":\"plausible\",\"completion_confidence\":\"plausible\"}",
            {"content": "c", "status": "pending", "priority": "high", "id": "3", "confidence": "plausible"}
        ]
    });
    let parsed = parse(input).expect("string-coerced items should parse");
    let todos = parsed.todos.expect("todos present");
    assert_eq!(todos.len(), 2);
    assert_eq!(
        todos[0].confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
    assert_eq!(
        todos[0].completion_confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
    assert_eq!(
        todos[1].confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
}

#[test]
fn normalizes_natural_and_case_varied_todo_statuses() {
    let parsed = parse(json!({
        "todos": [
            {"content": "a", "status": "done", "priority": "high", "id": "1", "confidence": "verified"},
            {"content": "b", "status": " Finished ", "priority": "low", "id": "2", "confidence": "validated"},
            {"content": "c", "status": "Canceled", "priority": "low", "id": "3", "confidence": "plausible"}
        ]
    }))
    .expect("status synonyms should parse");
    let statuses: Vec<_> = parsed
        .todos
        .expect("todos present")
        .into_iter()
        .map(|todo| todo.status)
        .collect();
    assert_eq!(statuses, ["completed", "completed", "cancelled"]);
}

#[test]
fn rejects_unknown_todo_statuses_with_valid_vocabulary() {
    let error = parse(json!({
        "todos": [
            {"content": "a", "status": "blocked", "priority": "high", "id": "1", "confidence": "plausible"}
        ]
    }))
    .err()
    .expect("unknown status should be rejected");
    let message = error.to_string();
    assert!(message.contains("invalid todo status \"blocked\""));
    assert!(message.contains("pending, in_progress, completed; use cancel"));
}

#[test]
fn accepts_empty_string_completion_confidence_as_none() {
    let input = json!({
        "todos": [
            {"content": "d", "status": "pending", "priority": "high", "id": "4", "confidence": "plausible", "completion_confidence": ""}
        ]
    });
    let parsed = parse(input).expect("empty string completion_confidence should parse");
    let todos = parsed.todos.expect("todos present");
    assert_eq!(
        todos[0].confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
    assert_eq!(todos[0].completion_confidence, None);
}

#[test]
fn empty_string_todos_means_read() {
    let parsed = parse(json!({"todos": ""})).expect("empty string should parse");
    assert!(parsed.todos.is_none());
}

#[test]
fn native_input_still_parses() {
    let input = json!({
        "todos": [
            {"content": "e", "status": "pending", "priority": "high", "id": "5", "confidence": "plausible"}
        ]
    });
    let parsed = parse(input).expect("native input should parse");
    assert_eq!(
        parsed.todos.expect("todos present")[0].confidence,
        Some(crate::todo::ConfidenceState::Plausible)
    );
}

#[test]
fn submitted_goals_require_an_explicit_delivery_state_after_normalization() {
    let valid = json!({"delivery_state": "not_started"});
    for invalid in [
        json!({}),
        json!({"delivery_state": null}),
        json!({"delivery_state": "  "}),
        json!({"end_to_end_ownership": "change_made"}),
    ] {
        let goals = json!([valid, invalid]);
        for input in [
            goals.clone(),
            json!(goals.to_string()),
            json!([valid, invalid.to_string()]),
        ] {
            let error = parse(json!({"goals": input}))
                .err()
                .expect("missing delivery state accepted");
            assert!(error.to_string().contains("goals[1].delivery_state"));
        }
    }
    let goals = json!([valid.to_string()]);
    assert!(parse(json!({"goals": goals.to_string()})).is_ok());
    for input in [
        json!({"plan": {}}),
        json!({"goals": null}),
        json!({"goals": []}),
    ] {
        assert!(parse(input).is_ok());
    }
}

#[test]
fn accepts_goals_and_plan_including_string_coercion() {
    let input = json!({
        "plan": {"user_intention": "make repository search feel instant", "understands_user_intent": "clear"},
        "goals": [
            {"delivery_state": "change_made", "group": "optimize grep", "closed_feedback_loop": "strong", "feedback_loop": "run the grep benchmark and compare p50"},
            {"delivery_state": "not_started", "closed_feedback_loop": "weak"}
        ]
    });
    let parsed = parse(input).expect("goals and plan should parse");
    let plan = parsed.plan.expect("plan present");
    assert_eq!(
        plan.understands_user_intent,
        Some(crate::todo::IntentUnderstanding::Clear)
    );
    assert_eq!(
        plan.user_intention.as_deref(),
        Some("make repository search feel instant")
    );
    let goals = parsed.goals.expect("goals present");
    assert_eq!(
        goals[0].closed_feedback_loop,
        Some(crate::todo::FeedbackLoopState::Strong)
    );
    assert_eq!(
        goals[0].feedback_loop.as_deref(),
        Some("run the grep benchmark and compare p50")
    );
    // Runtime parsing remains backward-compatible with stored or older
    // provider payloads even though the advertised schema requires the field.
    assert_eq!(goals[1].feedback_loop, None);
    assert_eq!(goals[1].group, None);
}

#[test]
fn stringified_plan_object_is_accepted() {
    let parsed = parse(json!({
        "plan": "{\"user_intention\":\"ship it\",\"understands_user_intent\":\"clear\"}"
    }))
    .expect("stringified plan should parse");
    let plan = parsed.plan.expect("plan present");
    assert_eq!(plan.user_intention.as_deref(), Some("ship it"));
    assert_eq!(
        plan.understands_user_intent,
        Some(crate::todo::IntentUnderstanding::Clear)
    );
}

#[test]
fn accepts_legacy_plan_alignment_key_but_serializes_the_new_name() {
    let parsed = parse(json!({
        "plan": {"user_intention_alignment": "clear"}
    }))
    .expect("legacy alignment key should remain readable");
    let plan = parsed.plan.expect("plan present");
    assert_eq!(
        plan.understands_user_intent,
        Some(crate::todo::IntentUnderstanding::Clear)
    );

    let serialized = serde_json::to_value(plan).expect("plan should serialize");
    assert_eq!(serialized["understands_user_intent"], "clear");
    assert!(serialized.get("user_intention_alignment").is_none());

    let legacy_field: TodoPlanField = serde_json::from_str("\"user_intention_alignment\"")
        .expect("legacy plan-change field should deserialize");
    assert_eq!(legacy_field, TodoPlanField::UnderstandsUserIntent);
    assert_eq!(
        serde_json::to_string(&legacy_field).expect("plan field should serialize"),
        "\"understands_user_intent\""
    );
}
