// Purpose: Check the final task review and automatic promotion of actionable follow-up directions.
// Invariants: Reject malformed directions before closing the last task and keep optional suggestions out of the pending queue.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/todo_tests/completion.rs
// ├── crates/jcode-app-core/src/tool/todo.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo_pause_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn completion_automatically_queues_all_non_optional_directions() {
    let _lock = crate::storage::lock_test_env();
    let _home = HomeGuard(jcode_env::var_os("JCODE_HOME"));
    let dir = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", dir.path());
    let tool = TodoTool::new();
    tool.execute(json!({"add":[item(json!({}))]}), context())
        .await
        .unwrap();
    let completion = json!({"update":[{"name":"Deploy", "status":"completed"}]});
    assert!(
        tool.execute(completion.clone(), context())
            .await
            .unwrap_err()
            .to_string()
            .contains("future_work")
    );
    for invalid in [
        json!(null),
        json!([{"name":"x", "relevance":"high"}]),
        json!([{"name":"   ","relevance":"necessary"}]),
        json!([{"name":"Test","relevance":"requested"},{"name":" test ","relevance":"optional"}]),
    ] {
        let mut input = completion.clone();
        input["future_work"] = invalid;
        assert!(tool.execute(input, context()).await.is_err());
    }
    assert_eq!(load_todos(SESSION).unwrap()[0].status, "pending");
    let mut input = completion;
    let logs = "Review rollout logs";
    let metrics = "Compare error rates";
    input["future_work"] = json!([
        {"name":"Check readback", "relevance":"requested"},
        {"name":"Verify handoff", "relevance":"necessary"},
        {"name":logs, "relevance":"related"},
        {"name":metrics, "relevance":"related"},
        {"name":"Polish charts", "relevance":"optional"}
    ]);
    let output = tool.execute(input, context()).await.unwrap();
    assert!(output.output.contains("Continue now"));
    assert!(output.output.contains("[requested] Check readback"));
    assert!(output.output.contains("[necessary] Verify handoff"));
    assert!(output.output.contains(&format!("[related] {logs}")));
    assert!(output.output.contains(&format!("[related] {metrics}")));
    let reminder = output.output.to_ascii_lowercase();
    assert!(reminder.contains("balance") && reminder.contains("swarm workers"));
    assert!(!reminder.contains("todo tool's add"));
    let todos = load_todos(SESSION).unwrap();
    assert_eq!(todos.len(), 5);
    assert!(
        todos[1..]
            .iter()
            .all(|t| t.status == "pending" && t.stage == Some(2))
    );
    assert_eq!(todos[3].content, logs);
    assert_eq!(todos[4].content, metrics);
    let mut policy = crate::todo::FollowUpPolicy::new(true);
    let mut snapshot = crate::todo::TodoSnapshot {
        todos,
        plan: load_plan(SESSION).unwrap(),
        ..Default::default()
    };
    let poke = policy.decide_after_turn(&snapshot, true).follow_up.unwrap();
    assert_eq!(poke.kind, crate::todo::FollowUpKind::IncompleteTodos);
    assert!(poke.message.contains("Check readback") && poke.message.contains("Verify handoff"));
    assert_eq!(snapshot.plan.future_work.len(), 5);
    for name in [logs, metrics] {
        assert!(poke.message.contains(name));
        let direction = snapshot
            .plan
            .future_work
            .iter()
            .find(|d| d.name == name)
            .unwrap();
        assert_eq!(direction.relevance, crate::todo::IntentRelevance::Related);
        assert_eq!(direction.promoted_in, Some(1));
    }
    assert!(!poke.message.contains("Polish charts"));
    let directions = snapshot.plan.future_work;
    // No intermediate add call. The remaining work is already on the checklist.
    tool.execute(
        json!({"update":[
            {"name":"Check readback", "status":"completed"},
            {"name":"Verify handoff", "status":"completed"}
        ]}),
        context(),
    )
    .await
    .unwrap();
    tool.execute(
        json!({"update":[
            {"name":logs, "status":"completed"},
            {"name":metrics, "status":"completed"}
        ], "plan":{"title":"Release"}, "future_work":[
            {"name":"CHECK  readback", "relevance":"necessary"},
            {"name":"REVIEW rollout  logs", "relevance":"related"}
        ]}),
        context(),
    )
    .await
    .unwrap();
    snapshot.todos = load_todos(SESSION).unwrap();
    snapshot.plan = load_plan(SESSION).unwrap();
    assert_eq!(snapshot.todos.len(), 5);
    assert!(
        snapshot
            .todos
            .iter()
            .all(|t| t.status == "completed" && t.content != "Polish charts")
    );
    assert_eq!(snapshot.plan.future_work, directions);
    let note = snapshot
        .plan
        .future_work
        .iter()
        .find(|d| d.name == "Polish charts")
        .unwrap();
    assert_eq!(note.relevance, crate::todo::IntentRelevance::Optional);
    assert_eq!(note.promoted_in, None);
    assert!(
        policy
            .decide_after_turn(&snapshot, true)
            .follow_up
            .is_none()
    );
    tool.execute(json!({"phases":[]}), context()).await.unwrap();
    assert!(load_plan(SESSION).unwrap().future_work.is_empty());
}
