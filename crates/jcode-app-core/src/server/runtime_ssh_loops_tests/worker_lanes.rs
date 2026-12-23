// Purpose: Exercise native todo mirroring and delegated lane ownership with a tool-owning provider.
// Invariants: Keep worker tasks with their owner and close completed lanes without spurious coordinator prompts.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests/worker_lanes.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// Claude Code stand-in: runs its own tools, offers no jcode `todo` tool, and
/// tracks part of its work with TodoWrite on its first turn.
#[derive(Clone, Default)]
struct NativeTodoProvider {
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for NativeTodoProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let mut events = Vec::new();
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            events.extend([
                StreamEvent::ToolUseStart {
                    id: "todo-call".into(),
                    name: "TodoWrite".into(),
                },
                StreamEvent::ToolInputDelta(
                    r#"{"todos":[{"content":"Edit README","status":"completed","activeForm":"Editing README"}]}"#
                        .into(),
                ),
                StreamEvent::ToolUseEnd,
                StreamEvent::ToolResult {
                    tool_use_id: "todo-call".into(),
                    content: "Todos have been modified successfully".into(),
                    is_error: false,
                },
            ]);
        }
        events.extend([
            StreamEvent::TextDelta("Lane work finished.".into()),
            StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            },
        ]);
        Ok(Box::pin(futures::stream::iter(events.into_iter().map(Ok))))
    }
    fn name(&self) -> &str {
        "native-todo-test"
    }
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn offers_todo_tool(&self) -> bool {
        false
    }
    fn supports_compaction(&self) -> bool {
        false
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// A coordinator with one spawned lane `lane:1:docs`, linked to `worker`.
fn link_spawned_lane(coordinator: &str, worker: &str) {
    let (todos, lane) =
        todo::stages::ensure_spawn_lane(&[], "docs", Some(1), "Write docs", None, "lane-1");
    todo::save_todos(coordinator, &todos).unwrap();
    todo::link_worker_lane(coordinator, worker, &lane).unwrap();
    for session in [coordinator, worker] {
        initialize_remote_session(session, true).unwrap();
    }
}

fn progress(todos: &[todo::TodoItem]) -> (usize, usize) {
    let done = todos.iter().filter(|t| t.status == "completed").count();
    (done, todos.len())
}

#[tokio::test]
async fn todo_less_backend_mirrors_todowrite_and_closes_its_lane_without_pokes() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let agent = |provider: &NativeTodoProvider| {
        Agent::new_with_initial_working_dir(
            Arc::new(provider.clone()),
            crate::tool::Registry::empty(),
            home.path().to_str(),
        )
    };
    let (worker_provider, coordinator_provider) = Default::default();
    let mut worker = agent(&worker_provider);
    let mut coordinator = agent(&coordinator_provider);
    let worker_id = worker.session_id().to_owned();
    let coordinator_id = coordinator.session_id().to_owned();
    link_spawned_lane(&coordinator_id, &worker_id);
    let mut bus = crate::bus::Bus::global().subscribe();

    let (tx, _rx) = mpsc::unbounded_channel();
    worker
        .run_once_streaming_mpsc("Begin your lane.", Vec::new(), None, tx.clone())
        .await
        .unwrap();
    run_followups(&mut worker, tx.clone()).await.unwrap();
    assert_eq!(
        worker_provider.calls.load(Ordering::SeqCst),
        1,
        "the worker's finished turn is not poked"
    );

    // TodoWrite joined the lane on both sides, and the turn end closed the
    // seeded task the backend could not see.
    let lane = todo::load_todos(&coordinator_id).unwrap();
    assert_eq!(progress(&lane), (2, 2));
    assert!(lane.iter().all(|t| {
        t.group.as_deref() == Some("docs") && t.assigned_to.as_deref() == Some(&*worker_id)
    }));
    assert_eq!(progress(&todo::load_todos(&worker_id).unwrap()), (2, 2));

    run_followups(&mut coordinator, tx).await.unwrap();
    assert_eq!(
        coordinator_provider.calls.load(Ordering::SeqCst),
        0,
        "the coordinator is not poked about the closed lane"
    );

    // Swarm todo progress (todoProgress over ACP) follows each worker change.
    let mut seen = Vec::new();
    while let Ok(event) = bus.try_recv() {
        if let crate::bus::BusEvent::TodoUpdated(event) = event
            && event.session_id == worker_id
        {
            seen.push(progress(&event.todos));
        }
    }
    assert_eq!(seen, [(1, 2), (2, 2)]);
}

#[tokio::test]
async fn native_worker_still_owns_and_is_poked_about_its_lane() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut worker = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let worker_id = worker.session_id().to_owned();
    link_spawned_lane("session_native_coordinator", &worker_id);
    let (tx, _rx) = mpsc::unbounded_channel();
    run_followups(&mut worker, tx).await.unwrap();
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        usize::from(todo::followup::INCOMPLETE_TODO_MAX_ATTEMPTS)
    );
    assert_eq!(
        progress(&todo::load_todos("session_native_coordinator").unwrap()),
        (0, 1)
    );
}
