// Purpose: Test the ambient tools through a full agent turn with the mock provider.
// Invariants: Each test runs in an isolated jcode home.
// Outbound module/file tree:
// tests/e2e/ambient/agent_tools.rs
// ├── external: serde_json [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// └── tests/e2e/test_support/mod.rs
use crate::test_support::*;

/// Test ambient tools: end_ambient_cycle via mock agent
#[tokio::test]
async fn test_ambient_end_cycle_tool() -> Result<()> {
    let _env = setup_test_env()?;
    let provider = MockProvider::new();

    // Mock: agent calls end_ambient_cycle tool
    let tool_input = serde_json::json!({
        "summary": "Merged 2 duplicate memories, pruned 1 stale memory",
        "memories_modified": 3,
        "compactions": 0
    })
    .to_string();

    provider.queue_response(vec![
        StreamEvent::ToolUseStart {
            id: "tool_001".to_string(),
            name: "end_ambient_cycle".to_string(),
        },
        StreamEvent::ToolInputDelta(tool_input),
        StreamEvent::ToolUseEnd,
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".to_string()),
        },
    ]);

    // After tool execution, the agent calls the provider again — mock a final response
    provider.queue_response(vec![
        StreamEvent::TextDelta("Cycle complete.".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let registry = Registry::new(provider.clone()).await;
    registry.register_ambient_tools().await;

    let mut agent = Agent::new(provider, registry);

    let response = agent.run_once_capture("Begin ambient cycle").await?;
    assert_eq!(response, "Cycle complete.");

    // The tool should have stored a cycle result
    let result = jcode::tool::ambient::take_cycle_result();
    assert!(result.is_some());
    let result = result.unwrap();
    assert_eq!(
        result.summary,
        "Merged 2 duplicate memories, pruned 1 stale memory"
    );
    assert_eq!(result.memories_modified, 3);
    assert_eq!(result.compactions, 0);

    Ok(())
}

/// Test ambient tools: request_permission via mock agent
#[tokio::test]
async fn test_ambient_request_permission_tool() -> Result<()> {
    let _env = setup_test_env()?;
    let provider = MockProvider::new();

    let tool_input = serde_json::json!({
        "action": "create_pull_request",
        "description": "Create PR for test fixes",
        "rationale": "Found 3 failing tests in auth module",
        "urgency": "high",
        "wait": false
    })
    .to_string();

    provider.queue_response(vec![
        StreamEvent::ToolUseStart {
            id: "tool_perm_001".to_string(),
            name: "request_permission".to_string(),
        },
        StreamEvent::ToolInputDelta(tool_input),
        StreamEvent::ToolUseEnd,
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".to_string()),
        },
    ]);

    // After tool execution, mock a final response
    provider.queue_response(vec![
        StreamEvent::TextDelta("Permission requested.".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let registry = Registry::new(provider.clone()).await;
    registry.register_ambient_tools().await;

    let mut agent = Agent::new(provider, registry);
    let ambient_session_id = agent.session_id().to_string();
    jcode::tool::ambient::register_ambient_session(ambient_session_id.clone());

    let response = agent.run_once_capture("Request permission").await?;
    jcode::tool::ambient::unregister_ambient_session(&ambient_session_id);
    assert_eq!(response, "Permission requested.");

    Ok(())
}

/// Test ambient tools: schedule_ambient via mock agent
#[tokio::test]
async fn test_ambient_schedule_tool() -> Result<()> {
    let _env = setup_test_env()?;
    let provider = MockProvider::new();

    let tool_input = serde_json::json!({
        "wake_in_minutes": 30,
        "context": "Check CI results and verify test fixes",
        "priority": "normal"
    })
    .to_string();

    provider.queue_response(vec![
        StreamEvent::ToolUseStart {
            id: "tool_sched_001".to_string(),
            name: "schedule_ambient".to_string(),
        },
        StreamEvent::ToolInputDelta(tool_input),
        StreamEvent::ToolUseEnd,
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".to_string()),
        },
    ]);

    // After tool execution, mock a final response
    provider.queue_response(vec![
        StreamEvent::TextDelta("Scheduled next cycle.".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let registry = Registry::new(provider.clone()).await;
    registry.register_ambient_tools().await;

    let mut agent = Agent::new(provider, registry);

    let response = agent.run_once_capture("Schedule next cycle").await?;
    assert_eq!(response, "Scheduled next cycle.");

    Ok(())
}

/// Test full ambient cycle simulation with mock provider
/// Simulates: agent receives prompt → uses tools → calls end_ambient_cycle
#[tokio::test]
async fn test_full_ambient_cycle_simulation() -> Result<()> {
    let _env = setup_test_env()?;
    let provider = MockProvider::new();

    // Turn 1: Agent calls end_ambient_cycle with full data
    let end_cycle_input = serde_json::json!({
        "summary": "Gardened memory graph: merged 2 duplicates about dark mode preference, pruned 1 stale memory with confidence 0.02, verified 5 facts against codebase.",
        "memories_modified": 6,
        "compactions": 1,
        "proactive_work": null,
        "next_schedule": {
            "wake_in_minutes": 45,
            "context": "Follow up on memory verification",
            "priority": "normal"
        }
    })
    .to_string();

    provider.queue_response(vec![
        StreamEvent::TextDelta("Starting ambient cycle...\n".to_string()),
        StreamEvent::ToolUseStart {
            id: "call_end".to_string(),
            name: "end_ambient_cycle".to_string(),
        },
        StreamEvent::ToolInputDelta(end_cycle_input),
        StreamEvent::ToolUseEnd,
        StreamEvent::MessageEnd {
            stop_reason: Some("tool_use".to_string()),
        },
    ]);

    // Turn 2: After end_ambient_cycle tool result, agent responds
    provider.queue_response(vec![
        StreamEvent::TextDelta("Ambient cycle completed successfully.".to_string()),
        StreamEvent::MessageEnd {
            stop_reason: Some("end_turn".to_string()),
        },
    ]);

    let provider: Arc<dyn jcode::provider::Provider> = Arc::new(provider);
    let registry = Registry::new(provider.clone()).await;
    registry.register_ambient_tools().await;

    let mut agent = Agent::new(provider.clone(), registry);
    agent.set_system_prompt("You are the jcode ambient maintenance agent.");

    let response = agent.run_once_capture("Begin your ambient cycle.").await?;

    assert!(response.contains("Ambient cycle completed"));

    // Verify end_ambient_cycle stored the result
    let result = jcode::tool::ambient::take_cycle_result();
    assert!(result.is_some());
    let result = result.unwrap();
    assert_eq!(result.memories_modified, 6);
    assert_eq!(result.compactions, 1);
    assert!(result.summary.contains("Gardened memory graph"));
    assert!(result.next_schedule.is_some());
    let sched = result.next_schedule.unwrap();
    assert_eq!(sched.wake_in_minutes, Some(45));
    assert!(sched.context.contains("Follow up"));

    Ok(())
}
