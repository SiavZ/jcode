// Purpose: Check single-line compaction copy and swarm action classification.
// Invariants: Keep method and usage visible and distinguish actions that can spawn agents from passive operations.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// └── external: serde_json [test]
use super::*;
use crate::message::ToolCall;

#[test]
fn compaction_message_is_one_line_with_method_and_usage() {
    let mut event = crate::compaction::CompactionEvent {
        trigger: "reactive".to_string(),
        pre_tokens: Some(180_000),
        post_tokens: Some(40_000),
        tokens_saved: Some(140_000),
        duration_ms: Some(1500),
        messages_dropped: None,
        messages_compacted: Some(100),
        summary_chars: Some(500),
        active_messages: Some(10),
    };
    for method in ["reactive", "proactive", "semantic", "manual", "automatic"] {
        event.trigger = method.to_string();
        assert_eq!(
            App::format_compaction_complete_message(&event, 200_000),
            format!("📦 Compacted ({method}): ~180,000 tokens (90.0%) → ~40,000 tokens (20.0%)")
        );
    }
    event.trigger = "hard_compact".to_string();
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency): ~180,000 tokens (90.0%) → ~40,000 tokens (20.0%)"
    );
    assert_eq!(
        App::format_compaction_complete_message(&event, 0),
        "📦 Compacted (emergency): ~180,000 tokens → ~40,000 tokens"
    );
    event.pre_tokens = None;
    event.post_tokens = None;
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency): 100 older messages summarized"
    );
    event.messages_compacted = None;
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency)"
    );
    event.post_tokens = Some(40_000);
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency): now ~40,000 tokens (20.0%)"
    );
    event.pre_tokens = Some(180_000);
    event.post_tokens = None;
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency): from ~180,000 tokens (90.0%)"
    );
    event.pre_tokens = Some(0);
    event.post_tokens = Some(0);
    assert_eq!(
        App::format_compaction_complete_message(&event, 200_000),
        "📦 Compacted (emergency): ~0 tokens (0.0%) → ~0 tokens (0.0%)"
    );
}

#[test]
fn experimental_feature_key_marks_swarm_spawn_actions() {
    let tool = ToolCall {
        id: "tc".to_string(),
        name: "swarm".to_string(),
        input: serde_json::json!({"action": "spawn", "prompt": "try it"}),
        intent: None,
        thought_signature: None,
    };

    assert_eq!(
        App::experimental_feature_key_for_tool(&tool),
        Some("swarm_spawn")
    );
}

#[test]
fn experimental_feature_key_marks_spawn_if_needed_assignment() {
    let tool = ToolCall {
        id: "tc".to_string(),
        name: "swarm".to_string(),
        input: serde_json::json!({"action": "assign_task", "spawn_if_needed": true}),
        intent: None,
        thought_signature: None,
    };

    assert_eq!(
        App::experimental_feature_key_for_tool(&tool),
        Some("swarm_spawn")
    );
}

#[test]
fn experimental_feature_key_ignores_non_spawning_swarm_actions() {
    let tool = ToolCall {
        id: "tc".to_string(),
        name: "swarm".to_string(),
        input: serde_json::json!({"action": "status"}),
        intent: None,
        thought_signature: None,
    };

    assert_eq!(App::experimental_feature_key_for_tool(&tool), None);
}
