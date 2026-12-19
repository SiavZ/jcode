// Purpose: Inspect serialized todo sessions for transition counts, confidence summaries and correlation identity.
// Invariants: Reject unapproved strings and suppress payloads and correlation IDs after opt-out.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/todos.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: uuid [test]
use super::*;

fn current_todo_payload(reason: SessionEndReason) -> serde_json::Value {
    let state = SESSION_STATE
        .lock()
        .expect("session state lock")
        .as_ref()
        .expect("active telemetry session")
        .clone();
    serde_json::to_value(lifecycle::todo_session_event(
        &state,
        reason,
        TELEMETRY_SCHEMA_VERSION,
        "test".to_string(),
        false,
        false,
        false,
    ))
    .expect("todo telemetry serializes")
}

pub(super) fn check_transitions() {
    record_todo_update(TodoTelemetryUpdate {
        todos_created: 3,
        current_incomplete: 2,
        list_size: 3,
        groups_completed: 1,
        groups_total: 2,
        confidence: TelemetryScoreSummary::from_scores([70, 80, 90]),
        ..Default::default()
    });
    record_todo_update(TodoTelemetryUpdate {
        todos_created: 1,
        todos_completed: 2,
        todos_abandoned: 1,
        current_incomplete: 1,
        list_size: 2,
        groups_completed: 2,
        groups_total: 3,
        confidence: TelemetryScoreSummary::from_scores([75, 95]),
        completion_confidence: TelemetryScoreSummary::from_scores([96, 100]),
        understands_user_intent: TelemetryScoreSummary::from_scores([94]),
        closed_feedback_loop: TelemetryScoreSummary::from_scores([85, 95]),
        feedback_loop_relevance: TelemetryScoreSummary::from_scores([75, 98]),
        feedback_loop_coverage: TelemetryScoreSummary::from_scores([75, 98]),
        end_to_end_ownership: TelemetryScoreSummary::from_scores([96, 100]),
    });
    {
        let mut session = SESSION_STATE.lock().unwrap();
        let state = session.as_mut().unwrap();
        increment_tool_category(state, ToolCategory::Todo);
        increment_tool_category(state, ToolCategory::Todo);
    }

    let payload = current_todo_payload(SessionEndReason::NormalExit);
    assert_eq!(payload["todos_created"], 4);
    assert_eq!(payload["todos_completed"], 2);
    assert_eq!(payload["todos_abandoned"], 2);
    assert_eq!(payload["todo_updates"], 2);
    assert_eq!(payload["groups_completed"], 2);
    assert_eq!(payload["groups_total"], 3);
    assert_eq!(payload["max_todo_list_size"], 3);
    assert_eq!(payload["confidence_min"], 75);
    assert_eq!(payload["confidence_mean"], 85.0);
    assert_eq!(payload["completion_confidence_count"], 2);
    assert_eq!(payload["feedback_loop_relevance_min"], 75);
    assert_eq!(payload["feedback_loop_relevance_count"], 2);
    assert_eq!(payload["feedback_loop_coverage_min"], 75);
    assert_eq!(payload["feedback_loop_coverage_count"], 2);
}

pub(super) fn check_empty_snapshot() {
    let payload = current_todo_payload(SessionEndReason::NormalExit);
    for field in [
        "todos_created",
        "todos_completed",
        "todos_abandoned",
        "todo_updates",
        "groups_completed",
        "groups_total",
        "max_todo_list_size",
        "confidence_count",
        "completion_confidence_count",
        "understands_user_intent_count",
        "closed_feedback_loop_count",
        "end_to_end_ownership_count",
    ] {
        assert_eq!(payload[field], 0, "{field}");
    }
    assert!(payload["confidence_min"].is_null());
    assert!(payload["confidence_mean"].is_null());
}

pub(super) fn check_string_fields() {
    record_todo_update(TodoTelemetryUpdate {
        todos_created: 1,
        current_incomplete: 1,
        list_size: 1,
        confidence: TelemetryScoreSummary::from_scores([88]),
        ..Default::default()
    });
    let payload = current_todo_payload(SessionEndReason::Disconnect);
    let allowed_string_fields = [
        "event_id",
        "id",
        "correlation_id",
        "event",
        "version",
        "os",
        "arch",
        "session_end_reason",
        "build_channel",
    ];

    fn reject_unapproved_strings(value: &serde_json::Value, field: Option<&str>, allowed: &[&str]) {
        match value {
            serde_json::Value::String(_) => assert!(
                field.is_some_and(|field| allowed.contains(&field)),
                "unapproved string field in todo telemetry: {field:?}"
            ),
            serde_json::Value::Array(values) => {
                for value in values {
                    reject_unapproved_strings(value, field, allowed);
                }
            }
            serde_json::Value::Object(values) => {
                for (key, value) in values {
                    reject_unapproved_strings(value, Some(key), allowed);
                }
            }
            _ => {}
        }
    }
    reject_unapproved_strings(&payload, None, &allowed_string_fields);
    assert_eq!(payload["id"], payload["correlation_id"]);
    assert_eq!(payload["event"], "todo_session");
    let correlation = payload["correlation_id"].as_str().unwrap();
    assert_eq!(
        uuid::Uuid::parse_str(correlation)
            .unwrap()
            .get_version_num(),
        4
    );
    assert!(!payload.to_string().contains("provider text"));
    assert!(!payload.to_string().contains("model text"));
}

pub(super) fn check_fresh_correlation() {
    let first = current_session_correlation_id().expect("first correlation id");
    begin_session("test", "test");
    let second = current_session_correlation_id().expect("second correlation id");
    assert_ne!(first, second);
    assert_eq!(uuid::Uuid::parse_str(&first).unwrap().get_version_num(), 4);
    assert_eq!(uuid::Uuid::parse_str(&second).unwrap().get_version_num(), 4);
}

pub(super) fn check_disabled_session() {
    begin_session("private-provider", "private-model");
    record_todo_update(TodoTelemetryUpdate {
        todos_created: 1,
        current_incomplete: 1,
        list_size: 1,
        ..Default::default()
    });
    end_session("private-provider", "private-model");
    let correlation = current_session_correlation_id();
    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();

    jcode_core::env::remove_var("JCODE_NO_TELEMETRY");
    assert!(SESSION_STATE.lock().unwrap().is_none());
    assert!(correlation.is_none());
    assert!(emitted.is_empty(), "opt-out emitted payloads: {emitted:?}");
}
