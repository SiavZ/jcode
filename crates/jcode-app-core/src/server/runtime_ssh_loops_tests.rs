// Purpose: Exercise persisted follow-up choices with a recording provider and delegated task state.
// Invariants: Honor host defaults, durable waits, delivery receipts and independent work across refreshes.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/interruption.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/policy.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/progress.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/turn_end.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/worker_lanes.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests/workflow.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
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
#![allow(clippy::await_holding_lock)]
use super::*;
use crate::message::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const RETRY_LIMIT: usize = todo::followup::INCOMPLETE_TODO_MAX_ATTEMPTS as usize;

fn open_snapshot() -> todo::followup::TodoSnapshot {
    todo::followup::TodoSnapshot {
        todos: vec![todo::TodoItem {
            id: "remote-task".into(),
            content: "finish remote work".into(),
            status: "pending".into(),
            priority: "high".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn enabled_state() -> LoopState {
    LoopState {
        poke_enabled: true,
        policy: todo::followup::FollowUpPolicy::new(true),
        ..Default::default()
    }
}

#[path = "runtime_ssh_loops_tests/policy.rs"]
mod policy;

#[derive(Clone, Default)]
struct RecordingProvider {
    calls: Arc<AtomicUsize>,
    tool_free_calls: &'static [usize],
    deny_first_tool: bool,
    policy_failures: &'static [usize],
    owns_agent_loop: bool,
    progress_session: Arc<std::sync::Mutex<Option<String>>>,
    progress_turns: usize,
    no_reply_turns: usize,
    /// End each real reply with a quiet wake drained after it.
    trailing_no_reply: bool,
    block_first_stream: Option<Arc<tokio::sync::Notify>>,
}

#[async_trait::async_trait]
impl Provider for RecordingProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if self.policy_failures.contains(&call) {
            bail!("invalid_request (cyber_policy): flagged on call {call}");
        }
        if call == 1
            && let Some(blocked) = self.block_first_stream.clone()
        {
            return Ok(Box::pin(futures::stream::once(async move {
                blocked.notify_one();
                std::future::pending::<Result<StreamEvent>>().await
            })));
        }
        if call <= self.no_reply_turns {
            return Ok(Box::pin(futures::stream::iter([Ok(
                StreamEvent::MessageEnd {
                    stop_reason: Some(crate::message::NO_REPLY_STOP_REASON.into()),
                },
            )])));
        }
        if call <= self.progress_turns
            && let Some(session_id) = self.progress_session.lock().unwrap().as_ref()
        {
            let mut snapshot = open_snapshot();
            snapshot.todos[0].content =
                format!("Complete remaining campaign work after step {call}");
            todo::save_todos(session_id, &snapshot.todos)?;
        }
        let mut events = Vec::new();
        if !self.tool_free_calls.contains(&call) {
            // Relay a completed tool round and then a text-only final message,
            // as the serverless client does. The todo list need not change.
            let id = format!("call-{call}");
            let denied = self.deny_first_tool && call == 1;
            events.extend([
                Ok(StreamEvent::ToolUseStart {
                    id: id.clone(),
                    name: "read".into(),
                }),
                Ok(StreamEvent::ToolInputDelta("{}".into())),
                Ok(StreamEvent::ToolUseEnd),
                Ok(StreamEvent::ToolResult {
                    tool_use_id: id,
                    content: if denied {
                        "Permission for this action has been denied. Reason: [Undermining Oversight].".into()
                    } else {
                        "result".into()
                    },
                    is_error: denied || call == 2,
                }),
            ]);
        }
        events.extend([
            Ok(StreamEvent::TextDelta(
                "A real remote model turn completed.".into(),
            )),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ]);
        if self.trailing_no_reply {
            events.push(Ok(StreamEvent::MessageEnd {
                stop_reason: Some(crate::message::NO_REPLY_STOP_REASON.into()),
            }));
        }
        Ok(Box::pin(futures::stream::iter(events)))
    }
    fn name(&self) -> &str {
        "remote-loop-test"
    }
    fn owns_agent_loop(&self) -> bool {
        self.owns_agent_loop
    }
    fn supports_compaction(&self) -> bool {
        false
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

struct RestoreHome(Option<std::ffi::OsString>);
impl Drop for RestoreHome {
    fn drop(&mut self) {
        if let Some(home) = &self.0 {
            crate::env::set_var("JCODE_HOME", home);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
        crate::config::Config::invalidate_cache();
    }
}

#[tokio::test]
async fn delegated_work_durable_await_survives_process_task_refresh() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session = agent.session_id().to_owned();
    *provider.progress_session.lock().unwrap() = Some(session.clone());
    let key = format!("loop-{session}");
    let wait = todo::await_dependency::dependency_id(&key, 1);
    let path = crate::storage::runtime_dir()
        .join(todo::await_dependency::STATE_DIR)
        .join(format!("{key}.json"));
    crate::storage::write_json_fast(&path, &json!({"key":key,"session_id":session,"created_at_unix_ms":1,"deadline_unix_ms":u64::MAX,"background":true})).unwrap();
    let mut todos = open_snapshot().todos;
    todos[0].waiting_on = vec![wait];
    todo::save_todos(&session, &todos).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    run_followups(&mut agent, tx.clone()).await.unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    run_followups(&mut agent, tx).await.unwrap();
    assert!(provider.calls.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn ordinary_session_enables_real_followups_without_client_opt_in() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    *provider.progress_session.lock().unwrap() = Some(session_id.clone());
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    assert!(!state_path(&session_id).unwrap().exists());
    let (tx, rx) = mpsc::unbounded_channel();
    // The daemon must continue with no observer attached and without a
    // client-specific subscription or an explicit /poke command.
    drop(rx);
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), RETRY_LIMIT);
    let persisted = std::fs::read(state_path(&session_id).unwrap()).unwrap();
    initialize_remote_session(&session_id, true).unwrap();
    assert_eq!(
        std::fs::read(state_path(&session_id).unwrap()).unwrap(),
        persisted
    );
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(
        provider.calls.load(Ordering::SeqCst),
        RETRY_LIMIT,
        "reattaching must not reset retry budgets"
    );

    control(&session_id, "poke", &["off".into()])
        .unwrap()
        .unwrap();
    initialize_remote_session(&session_id, true).unwrap();
    assert!(
        !read_state(&state_path(&session_id).unwrap())
            .unwrap()
            .poke_enabled
    );
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), RETRY_LIMIT);

    // Arming needs no Agent lock and does not launch an overlapping turn.
    assert!(
        control_for_turn(&session_id, "poke", &[], false)
            .unwrap()
            .is_none()
    );
    let (data, message) = control_for_turn(&session_id, "poke", &[], true)
        .unwrap()
        .unwrap();
    assert!(message.contains("next turn boundary"));
    assert_eq!(data["poke_enabled"], true);
    assert!(data.get("next_prompt").is_none());
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2 * RETRY_LIMIT);

    initialize_remote_session("remote-disabled", false).unwrap();
    initialize_remote_session("remote-disabled", true).unwrap();
    assert!(
        !read_state(&state_path("remote-disabled").unwrap())
            .unwrap()
            .poke_enabled
    );
}

#[tokio::test]
async fn legacy_related_directions_do_not_dispatch_a_review_across_daemon_reload() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session = agent.session_id().to_owned();
    let mut s = open_snapshot();
    s.todos[0].status = "completed".into();
    s.plan.future_work.push(todo::FutureDirection {
        name: "Confirm target readback".into(),
        relevance: todo::IntentRelevance::Related,
        promoted_in: None,
    });
    todo::save_todos(&session, &s.todos).unwrap();
    todo::save_plan(&session, &s.plan).unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    initialize_remote_session(&session, true).unwrap();
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    // A changed assessment resets the final-response latch, but must not
    // turn a historical direction into a fresh model request.
    s.plan.title = Some("Updated".into());
    todo::save_plan(&session, &s.plan).unwrap();
    initialize_remote_session(&session, true).unwrap();
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn undelivered_goal_continues_once_after_last_attempt_finishes() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session = agent.session_id().to_owned();
    let mut s = open_snapshot();
    s.todos[0].status = "completed".into();
    todo::save_todos(&session, &s.todos).unwrap();
    todo::save_goals(
        &session,
        &[todo::TodoGoal {
            delivery_state: Some(todo::DeliveryState::Undelivered),
            verification_state: Some(todo::VerificationState::CheckedEndToEnd),
            ..Default::default()
        }],
    )
    .unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    drop(rx);
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    initialize_remote_session(&session, true).unwrap();
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn ordinary_session_respects_host_default_off_and_explicit_on() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    std::fs::write(
        home.path().join("config.toml"),
        "[features]\nauto_poke = false\n",
    )
    .unwrap();
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider::default();
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    let session_id = agent.session_id().to_string();
    *provider.progress_session.lock().unwrap() = Some(session_id.clone());
    todo::save_todos(&session_id, &open_snapshot().todos).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    run_followups(&mut agent, tx.clone()).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(
        !read_state(&state_path(&session_id).unwrap())
            .unwrap()
            .poke_enabled
    );
    assert!(
        matches!(rx.try_recv(), Ok(ServerEvent::Notification { message, .. }) if message.contains("Auto-poke skipped: auto-poke is off"))
    );

    control(&session_id, "poke", &["on".into()])
        .unwrap()
        .unwrap();
    run_followups(&mut agent, tx).await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), RETRY_LIMIT);
    let mut notices = 0;
    while let Ok(event) = rx.try_recv() {
        match event {
            ServerEvent::Notification { from_name, .. }
                if from_name.as_deref() == Some("daemon continuation") =>
            {
                notices += 1
            }
            ServerEvent::Done { .. } => panic!("internal continuation must not publish Done"),
            _ => {}
        }
    }
    assert_eq!(
        notices, RETRY_LIMIT,
        "observers see every daemon-owned continuation"
    );
}

#[test]
fn worker_lanes_wait_for_dispatch_without_poking_the_coordinator() {
    let mut snapshot = open_snapshot();
    snapshot.todos[0].lane_owner = Some("worker".into());
    snapshot.defer_worker_lanes = true;

    let mut state = enabled_state();
    assert!(next_followup(&mut state, &snapshot).follow_up.is_none());

    let mut independent = open_snapshot().todos.remove(0);
    independent.content = "Review the worker report".into();
    snapshot.todos.push(independent);
    let poke = next_followup(&mut state, &snapshot).follow_up.unwrap();
    assert!(poke.message.contains("Review the worker report"));
    assert!(!poke.message.contains("finish remote work"));
}

#[path = "runtime_ssh_loops_tests/interruption.rs"]
mod interruption;
#[path = "runtime_ssh_loops_tests/progress.rs"]
mod progress;
#[path = "runtime_ssh_loops_tests/turn_end.rs"]
mod turn_end;
#[path = "runtime_ssh_loops_tests/worker_lanes.rs"]
mod worker_lanes;
#[path = "runtime_ssh_loops_tests/workflow.rs"]
mod workflow;
