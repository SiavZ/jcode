// Purpose: Verify which swarm member appears on a spawn result card, including nested and prefixed results.
// Invariants: Keep descendant updates from changing the parent card and reject ambiguous labels or unmatched results.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/prepare/swarm.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare.rs
// ├── crates/jcode-tui/src/tui/ui_transitions.rs
// └── external: serde_json [test]
use super::*;

fn nested_chat_swarm_member(
    session_id: &str,
    parent_id: &str,
    name: &str,
    label: &str,
    todo: &str,
) -> crate::protocol::SwarmMemberStatus {
    let mut member = chat_swarm_member(session_id);
    member.friendly_name = Some(name.to_string());
    member.task_label = Some(label.to_string());
    member.report_back_to_session_id = Some(parent_id.to_string());
    member.todo_progress = Some((0, 1));
    member.todo_items = vec![crate::protocol::SwarmTodoItem {
        content: todo.to_string(),
        status: "in_progress".to_string(),
        tool_intents: Vec::new(),
    }];
    member
}

#[test]
fn test_prepare_messages_keeps_transcript_card_stable_with_nested_descendants() {
    let root_id = "root-reviewer";
    let child_a = nested_chat_swarm_member(
        "child-auth-tests",
        root_id,
        "otter",
        "Auth tests",
        "Run authentication integration tests",
    );
    let child_b = nested_chat_swarm_member(
        "child-token-audit",
        root_id,
        "owl",
        "Token audit",
        "Audit JWT validation",
    );
    let grandchild = nested_chat_swarm_member(
        "grandchild-race-check",
        "child-token-audit",
        "turtle",
        "Race-condition check",
        "Fuzz refresh-token rotation",
    );
    let unrelated = nested_chat_swarm_member(
        "unrelated-worker",
        "another-root",
        "fox",
        "Unrelated worker",
        "Must not appear here",
    );
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: format!("Spawned new agent: {root_id}"),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-nested-spawn".to_string(),
                name: "swarm".to_string(),
                input: serde_json::json!({"action": "spawn", "label": "API reviewer"}),
                intent: Some("Spawn an authentication reviewer".to_string()),
                thought_signature: None,
            }),
        }],
        transcript_swarm_members: Some(vec![
            chat_swarm_member(root_id),
            child_a,
            child_b,
            grandchild,
            unrelated,
        ]),
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 40)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>();
    let all = rendered.join("\n");
    // The transcript deliberately renders only the spawned member's stable
    // one-line card. Descendant trees, todos, and current work live on the
    // dedicated live swarm page so chat rows do not churn.
    let root = rendered
        .iter()
        .position(|line| line.contains("🐄 ● API reviewer"))
        .unwrap_or_else(|| panic!("missing root card: {all}"));
    assert!(
        rendered[root].contains("Working"),
        "root card should show status: {all}"
    );
    assert!(
        !all.contains("Auth tests") && !all.contains("Token audit"),
        "descendants must not render in the transcript: {all}"
    );
    assert!(
        !all.contains("Run authentication integration tests")
            && !all.contains("Fuzz refresh-token rotation"),
        "nested current work must not render in the transcript: {all}"
    );
    assert!(!all.contains("Unrelated worker"), "rendered={all}");
    assert!(!all.contains("Must not appear here"), "rendered={all}");
}

#[test]
fn test_prepare_messages_uses_exact_spawn_member_outside_gallery_subtree() {
    let session_id = "spawned-session-outside-filter";
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: format!("Spawned new agent: {session_id}"),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-spawn-filter-race".to_string(),
                name: "swarm".to_string(),
                input: serde_json::json!({"action": "spawn", "label": "API reviewer"}),
                intent: Some("Spawn an authentication reviewer".to_string()),
                thought_signature: None,
            }),
        }],
        // Simulate a stale/missing ownership edge excluding the member from the
        // persistent gallery while the authoritative spawn result still names it.
        swarm_members: Vec::new(),
        transcript_swarm_members: Some(vec![chat_swarm_member(session_id)]),
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 30)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("🐄 ● API reviewer"),
        "rendered={rendered}"
    );
}

#[test]
fn test_prepare_messages_matches_real_prefixed_spawn_result_without_input_metadata() {
    let session_id = "spawned-session-123";
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: format!("[swarm] Spawned new agent: {session_id}"),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-spawn".to_string(),
                name: "swarm".to_string(),
                input: serde_json::Value::Null,
                intent: None,
                thought_signature: None,
            }),
        }],
        swarm_members: vec![chat_swarm_member(session_id)],
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 30)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("🐄 ● API reviewer"),
        "rendered={rendered}"
    );
}

#[test]
fn test_prepare_messages_does_not_attach_member_to_unmatched_spawn_result() {
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: "Spawned new agent: another-session".to_string(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-spawn".to_string(),
                name: "swarm".to_string(),
                input: serde_json::json!({"action": "spawn", "label": "reviewer"}),
                intent: None,
                thought_signature: None,
            }),
        }],
        swarm_members: vec![chat_swarm_member("spawned-session-123")],
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 30)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !rendered.contains("🐄 ● API reviewer"),
        "rendered={rendered}"
    );
}

#[test]
fn test_prepare_messages_matches_spawn_member_by_unique_label_when_result_is_reformatted() {
    let mut member = chat_swarm_member("spawned-session-123");
    member.task_label = Some("API reviewer".to_string());
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: "Agent created successfully".to_string(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-spawn".to_string(),
                name: "swarm".to_string(),
                input: serde_json::json!({"action": "spawn", "label": "API reviewer"}),
                intent: Some("Spawn an authentication reviewer".to_string()),
                thought_signature: None,
            }),
        }],
        swarm_members: vec![member],
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 30)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rendered.contains("🐄 ● API reviewer"),
        "rendered={rendered}"
    );
}

#[test]
fn test_prepare_messages_does_not_guess_when_spawn_label_is_ambiguous() {
    let mut first = chat_swarm_member("spawned-session-123");
    first.task_label = Some("reviewer".to_string());
    let mut second = chat_swarm_member("spawned-session-456");
    second.task_label = Some("reviewer".to_string());
    let state = TestState {
        display_messages: vec![DisplayMessage {
            role: "tool".to_string(),
            content: "Agent created successfully".to_string(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(ToolCall {
                id: "call-spawn".to_string(),
                name: "swarm".to_string(),
                input: serde_json::json!({"action": "spawn", "label": "reviewer"}),
                intent: None,
                thought_signature: None,
            }),
        }],
        swarm_members: vec![first, second],
        ..Default::default()
    };

    let rendered = prepare::prepare_messages(&state, 110, 30)
        .materialize_all_lines()
        .iter()
        .map(extract_line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !rendered.contains("🐄 ● API reviewer"),
        "rendered={rendered}"
    );
}
