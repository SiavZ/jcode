// Purpose: Check that the todo schema stays compact, declares add fields consistently, rejects update fields the open schema misses, conforms to Gemini and advertises intent.
// Invariants: Schema descriptions stay under their byte budget and the Gemini dialect reports no unsupported constructs.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests/schema.rs
// ├── crates/jcode-app-core/src/tool/todo/schema.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-schema-dialect/src/conformance.rs
// ├── crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn model_facing_descriptions_stay_compact() {
    fn description_bytes(value: &Value) -> usize {
        match value {
            Value::Object(fields) => fields
                .iter()
                .map(|(key, value)| {
                    if key == "description" && value.is_string() {
                        value.as_str().unwrap().len()
                    } else {
                        description_bytes(value)
                    }
                })
                .sum(),
            Value::Array(values) => values.iter().map(description_bytes).sum(),
            _ => 0,
        }
    }

    let tool = TodoTool::new();
    let schema = tool.parameters_schema();
    let bytes = tool.description().len() + description_bytes(&schema);
    println!(
        "todo description bytes: {bytes}; schema bytes: {}",
        schema.to_string().len()
    );
    // Item-field guidance is written once, on add. Other routes are open.
    assert!(bytes < 2_800, "todo descriptions grew to {bytes} bytes");
    assert!(
        // Upstream's future_work field adds about 550 bytes to the fork's schema.
        schema.to_string().len() < 7_300,
        "todo schema grew to {} bytes",
        schema.to_string().len()
    );
    let add = &schema["properties"]["add"]["items"]["properties"];
    for field in ["description", "status", "priority", "lane", "phase"] {
        assert!(add[field].get("description").is_none(), "add.{field}");
    }
    let phase_item = &schema["properties"]["phases"]["items"]["properties"]["lanes"]["items"]["properties"]
        ["items"]["items"]["properties"];
    for (field, property) in phase_item.as_object().unwrap() {
        assert!(
            property.get("description").is_none(),
            "phases.{field} repeats a description already given on add"
        );
    }
    assert_eq!(phase_item.as_object().unwrap().len(), 4);
    for field in ["status", "confidence"] {
        assert_eq!(phase_item[field]["enum"], add[field]["enum"]);
    }
    assert_eq!(
        schema["properties"]["phases"]["items"]["properties"]["lanes"]["items"]["properties"]["items"]
            ["items"]["additionalProperties"],
        true
    );
    // update lists only what add does not already describe.
    let update = &schema["properties"]["update"]["items"];
    let mut fields: Vec<&String> = update["properties"].as_object().unwrap().keys().collect();
    fields.sort();
    assert_eq!(fields, ["name", "rename_to"]);
    assert_eq!(update["additionalProperties"], true);
}

#[test]
fn update_rejects_fields_the_open_schema_cannot_catch() {
    let stored = || json!([{"id": "a", "content": "a", "status": "pending", "priority": "high"}]);
    let error = apply_todo_patch(
        json!({"update": [{"id": "a", "statuss": "completed"}]}),
        stored,
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("unknown update field \"statuss\""),
        "{error}"
    );

    let patched = apply_todo_patch(
        json!({"update": [{
            "id": "a", "status": "in_progress", "priority": "low", "lane": "x", "phase": 2,
            "confidence": "plausible", "waiting_on": {"ids": ["t1"], "reason": "build"}
        }]}),
        stored,
    )
    .unwrap();
    assert_eq!(patched["todos"][0]["status"], "in_progress");
    assert_eq!(patched["todos"][0]["group"], "x");
}

#[test]
fn add_schema_declares_all_todo_fields_and_conforms_to_gemini() {
    let schema = TodoTool::new().parameters_schema();
    let add = &schema["properties"]["add"]["items"];
    for (name, property) in schema["properties"]["phases"]["items"]["properties"]["lanes"]["items"]
        ["properties"]["items"]["items"]["properties"]
        .as_object()
        .unwrap()
    {
        // Core fields stay typed; enum vocabulary and optional fields live on add.
        assert_eq!(add["properties"][name]["type"], property["type"], "{name}");
    }
    assert_eq!(add["properties"]["after"]["type"], "string");
    let errors = jcode_schema_dialect::must_not_contain_unsupported_constructs(
        &jcode_schema_dialect::dialect::apply(&schema, &jcode_schema_dialect::registry::GEMINI),
        &jcode_schema_dialect::registry::GEMINI,
    );
    assert!(errors.is_empty(), "{errors:?}");
    for name in add["required"].as_array().unwrap() {
        assert!(add["properties"].get(name.as_str().unwrap()).is_some());
    }
}

#[test]
fn schema_advertises_intent_and_todos() {
    let schema = TodoTool::new().parameters_schema();
    let props = schema
        .get("properties")
        .and_then(|v| v.as_object())
        .expect("todo schema should have properties");
    assert_eq!(props.len(), 8);
    assert!(props.contains_key("future_work"));
    assert!(props.contains_key("intent"));
    assert!(props.contains_key("phases"));
    assert!(!props.contains_key("todos"));
    assert!(props.contains_key("plan"));
    assert!(props.contains_key("goals"));
    for patch in ["update", "add", "cancel"] {
        assert!(
            props.contains_key(patch),
            "{patch} patch mode should be offered"
        );
    }

    let item = props["phases"]["items"]["properties"]["lanes"]["items"]["properties"]["items"]
        .get("items")
        .and_then(|v| v.as_object())
        .expect("todos should describe item objects");
    let required = item
        .get("required")
        .and_then(|v| v.as_array())
        .expect("todo item should advertise required fields");
    assert!(required.iter().any(|v| v == "confidence"));
    let item_props = item
        .get("properties")
        .and_then(|v| v.as_object())
        .expect("todo item should advertise properties");
    assert!(!item_props.contains_key("phase"));
    assert!(!item_props.contains_key("lane"));
    assert!(!item_props.contains_key("stage"));
    assert!(!item_props.contains_key("group"));
    assert!(item_props.contains_key("confidence"));
    assert!(!item_props.contains_key("completion_confidence"));
    assert!(props["add"]["items"]["properties"]["completion_confidence"].is_object());
    assert!(!item_props.contains_key("closed_feedback_loop"));
    assert_eq!(
        props["add"]["items"]["properties"]["confidence"]["description"],
        "Evidence that the task can be completed correctly."
    );

    let plan_props = props["plan"]
        .get("properties")
        .and_then(|v| v.as_object())
        .expect("plan should describe properties");
    assert!(plan_props.contains_key("user_intention"));
    assert!(plan_props.contains_key("understands_user_intent"));
    assert!(!plan_props.contains_key("alignment_score"));
    assert!(!plan_props.contains_key("user_intention_alignment"));
    assert_eq!(plan_props["title"]["type"], "string");
    assert_eq!(plan_props.len(), 3);
    let plan_required = props["plan"]["required"]
        .as_array()
        .expect("plan should advertise required fields");
    assert!(plan_required.iter().any(|value| value == "user_intention"));
    assert!(
        plan_required
            .iter()
            .any(|value| value == "understands_user_intent")
    );

    let goal_props = props["goals"]
        .get("items")
        .and_then(|v| v.get("properties"))
        .and_then(|v| v.as_object())
        .expect("goals should describe item objects");
    assert!(goal_props.contains_key("group"));
    assert!(goal_props.contains_key("closed_feedback_loop"));
    assert!(goal_props.contains_key("feedback_loop"));
    assert!(goal_props.contains_key("feedback_loop_relevance"));
    assert!(goal_props.contains_key("feedback_loop_coverage"));
    assert!(goal_props.contains_key("feedback_loop_traceability"));
    assert!(goal_props.contains_key("delivery_state"));
    assert!(goal_props.contains_key("difficulty"));
    assert!(goal_props.contains_key("autonomy"));
    assert!(goal_props.contains_key("iteration_maturity"));
    assert!(goal_props.contains_key("stopping_evidence"));
    assert!(!goal_props.contains_key("end_to_end_ownership"));
    // Intent lives on the plan, not per goal.
    assert!(!goal_props.contains_key("user_intention"));
    assert!(!goal_props.contains_key("alignment_score"));
    assert!(!goal_props.contains_key("objective"));
    assert!(goal_props.contains_key("cannot_complete"));
    assert_eq!(goal_props.len(), 13);
    assert_eq!(
        goal_props["feedback_loop_relevance"]["enum"],
        json!([
            "indirect",
            "synthetic",
            "representative",
            "acceptance_blocked",
            "acceptance_aligned"
        ])
    );
    let relevance_description = goal_props["feedback_loop_relevance"]["description"]
        .as_str()
        .expect("feedback-loop relevance should explain every state");
    for required_concept in [
        "mocks/custom harness",
        "real interfaces",
        "externally blocked",
        "never substitutes only",
    ] {
        assert!(relevance_description.contains(required_concept));
    }

    let goal_required = props["goals"]["items"]["required"]
        .as_array()
        .expect("goals should advertise required fields");
    assert!(
        goal_required
            .iter()
            .any(|value| value == "closed_feedback_loop")
    );
    assert!(goal_required.iter().any(|value| value == "feedback_loop"));
    assert!(goal_required.iter().any(|value| value == "delivery_state"));
    assert_eq!(goal_props["delivery_state"]["type"], "string");
    assert!(
        goal_props["delivery_state"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("undelivered"))
    );
    assert!(
        goal_required
            .iter()
            .any(|value| value == "feedback_loop_relevance")
    );
    assert!(
        goal_required
            .iter()
            .any(|value| value == "feedback_loop_coverage")
    );
    assert!(
        goal_required
            .iter()
            .any(|value| value == "feedback_loop_traceability")
    );

    assert!(
        plan_props["understands_user_intent"]
            .get("description")
            .is_none()
    );
    // Deferred continuation messages are intentionally concise. Preserve
    // their actionable guidance without requiring the legacy long rubric.
    for required_concept in [
        "Understand the user's intent better",
        "Try to avoid asking the user",
        "Make sure the todo is up to date",
    ] {
        assert!(
            crate::todo::TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE.contains(required_concept),
            "intent gate message omitted {required_concept}"
        );
    }
    let feedback_description = goal_props["feedback_loop"]
        .get("description")
        .and_then(Value::as_str)
        .expect("feedback loop should describe requirement-to-check coverage");
    let feedback_description_lower = feedback_description.to_ascii_lowercase();
    assert!(
        feedback_description_lower.contains("check for each requirement"),
        "feedback_loop description omitted per-requirement check coverage: {feedback_description}"
    );
    for required_concept in [
        "Your feedback loop isn't good enough",
        "Think about what feedback loops you need",
        "Make sure the todo is up to date",
    ] {
        assert!(
            crate::todo::TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE.contains(required_concept),
            "feedback gate message omitted {required_concept}"
        );
    }
    assert_eq!(
        goal_props["delivery_state"]["enum"],
        json!(["undelivered", "partially_delivered", "delivered"])
    );
    assert_eq!(
        goal_props["verification_state"]["enum"],
        json!(["unchecked", "checked_in_isolation", "checked_end_to_end"])
    );
    assert!(
        !goal_required
            .iter()
            .any(|value| value == "verification_state")
    );

    let loop_description = goal_props["closed_feedback_loop"]
        .get("description")
        .and_then(Value::as_str)
        .expect("closed feedback loop should describe the assessment neutrally");
    assert!(!loop_description.to_ascii_lowercase().contains("threshold"));

    let model_visible_schema = serde_json::to_string(&schema)
        .expect("todo schema should serialize")
        .to_ascii_lowercase();
    for disclosure in [
        "threshold",
        "quality gate",
        "internal quality check",
        "not jump",
        "test that passes",
        "isn't high enough",
    ] {
        assert!(
            !model_visible_schema.contains(disclosure),
            "model-visible todo schema disclosed calibration wording: {disclosure}"
        );
    }
    for required_guidance in [
        "real interfaces",
        "edge_and_integration_paths",
        "check for each requirement",
    ] {
        assert!(
            model_visible_schema.contains(required_guidance),
            "todo schema omitted generic validation guidance: {required_guidance}"
        );
    }
    for domain_hint in [
        "visual quality",
        "screenshot",
        "browser",
        "viewport",
        "console error",
    ] {
        assert!(
            !model_visible_schema.contains(domain_hint),
            "model-visible todo schema biased visual-work feedback: {domain_hint}"
        );
    }
}
