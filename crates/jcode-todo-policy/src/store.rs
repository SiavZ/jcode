// Purpose: Read todo snapshots, reconcile worker lanes, identify running dependencies and persist follow-up effects.
// Invariants: Consult only referenced jobs for the session, isolate test task directories and propagate failed review acknowledgements.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/await_dependency.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// ├── crates/jcode-todo-policy/src/store/files.rs
// ├── crates/jcode-todo-policy/src/store/tests.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo/patch.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/persistence/tests.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// └── crates/jcode-todo-policy/src/store/tests.rs
//! On-disk layout of a session's todo state, shared by the runtime (which
//! writes it) and the harness bridge (which serves it to SDK clients).
//!
//! Everything lives under `<jcode home>/todos/`. Missing files mean absent
//! state. Tolerant readers report damaged/unreadable state without logging its contents.

use crate::followup::{TodoEffects, TodoSnapshot};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Private policy. Never include this duration in model-facing text.
pub const LONG_SESSION_REVIEW_AFTER_SECS: i64 = 30 * 60;

mod files;
pub use files::{TodoFile, is_safe_session_id, todo_file_path};
use files::{read_optional, read_or_default, warn_state_read_failure};

/// Cancellation history is stored separately from the active plan.
mod cancellation;
pub use cancellation::{
    TodoCancellation, append_cancellations, load_cancellations, path as cancellation_path,
};

/// Persisted long-session review clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoReviewState {
    pub cycle_started_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    pub review_delivered: bool,
}

impl TodoReviewState {
    pub fn is_due(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        !self.review_delivered
            && now - self.cycle_started_at
                >= chrono::Duration::seconds(LONG_SESSION_REVIEW_AFTER_SECS)
    }
}

/// Prepare a session's todos for saving. Linked workers always retain their
/// coordinator-assigned lane identity, including in their own persisted list.
/// Coordinator-only links and unlinked sessions do not constrain authored lanes.
pub fn canonicalize_worker_todos(
    home: &Path,
    session_id: &str,
    todos: &[crate::TodoItem],
) -> Vec<crate::TodoItem> {
    let links: Vec<crate::stages::LaneLink> =
        read_or_default(&todo_file_path(home, session_id, TodoFile::LaneLinks));
    let Some(link) = links.iter().find(|link| link.worker == session_id) else {
        return todos.to_vec();
    };
    if !is_safe_session_id(&link.coordinator) {
        return todos.to_vec();
    }
    let coordinator_todos = read_or_default::<Vec<crate::TodoItem>>(&todo_file_path(
        home,
        &link.coordinator,
        TodoFile::Todos,
    ));
    crate::stages::canonicalize_worker_lane(&coordinator_todos, link, todos)
}

/// Validate a write in the complete coordinator graph when this is a worker.
pub fn validate_session_lane_dependencies(
    home: &Path,
    session_id: &str,
    todos: &[crate::TodoItem],
) -> Result<(), String> {
    let links: Vec<crate::stages::LaneLink> =
        read_or_default(&todo_file_path(home, session_id, TodoFile::LaneLinks));
    if let Some(link) = links.iter().find(|link| link.worker == session_id)
        && is_safe_session_id(&link.coordinator)
    {
        let coordinator: Vec<crate::TodoItem> =
            read_or_default(&todo_file_path(home, &link.coordinator, TodoFile::Todos));
        // Worker snapshots omit prerequisite lanes. Validate their canonicalized
        // replacement in the coordinator's full graph instead.
        if let Some(merged) = crate::stages::merge_worker_lane(&coordinator, link, todos) {
            return crate::stages::validate_lane_dependencies(&merged);
        }
        if coordinator
            .iter()
            .any(|todo| crate::stages::lane_id(todo) == link.lane)
        {
            return crate::stages::validate_lane_dependencies(&coordinator);
        }
    }
    crate::stages::validate_lane_dependencies(todos)
}

/// Background task status and output files, shared by every jcode process of
/// this OS user. A test process gets one private directory instead, so its
/// tasks and cleanups never touch the user's live tasks.
pub fn background_task_dir() -> PathBuf {
    if !jcode_storage::is_test_process() {
        return std::env::temp_dir().join("jcode-bg-tasks");
    }
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        // shortcut: the directory outlives the process; the OS temp cleaner removes it.
        std::env::temp_dir().join(format!(
            "jcode-test-bg-tasks-{}-{nanos:x}",
            std::process::id()
        ))
    })
    .clone()
}

/// Read everything the follow-up policy needs. Never fails: absent state is
/// an empty snapshot.
pub fn load_snapshot(home: &Path, session_id: &str) -> TodoSnapshot {
    load_snapshot_with_background_dir(home, session_id, &background_task_dir())
}

fn load_snapshot_with_background_dir(
    home: &Path,
    session_id: &str,
    background_dir: &Path,
) -> TodoSnapshot {
    let path = |file| todo_file_path(home, session_id, file);
    let review: Option<TodoReviewState> = match read_optional(&path(TodoFile::ReviewState)) {
        Ok(review) => review,
        Err(_) => {
            warn_state_read_failure();
            None
        }
    };
    let todos: Vec<crate::TodoItem> = read_or_default(&path(TodoFile::Todos));
    let running_background_tasks = running_dependencies(&todos, session_id, background_dir);
    TodoSnapshot {
        todos,
        plan: read_or_default(&path(TodoFile::Plan)),
        goals: read_or_default(&path(TodoFile::Goals)),
        gate_observations: read_or_default(&path(TodoFile::GateObservations)),
        long_session_review_due: review.is_some_and(|state| state.is_due(chrono::Utc::now())),
        running_background_tasks,
        running_workers: Vec::new(),
        defer_worker_lanes: false,
    }
}

/// Read only referenced tasks, never unrelated sessions' background state.
/// The daemon owns status reconciliation. Missing/malformed/terminal records
/// are deliberately actionable rather than an excuse to wait forever.
fn running_dependencies(
    todos: &[crate::TodoItem],
    session_id: &str,
    directory: &Path,
) -> Vec<String> {
    let mut running = std::collections::BTreeSet::new();
    for id in todos.iter().flat_map(|todo| &todo.waiting_on) {
        if crate::await_dependency::running(&jcode_storage::runtime_dir(), id, session_id) {
            running.insert(id.clone());
            continue;
        }
        if !is_safe_session_id(id) {
            continue;
        }
        let status: serde_json::Value =
            read_or_default(&directory.join(format!("{id}.status.json")));
        if status["task_id"].as_str() == Some(id)
            && status["session_id"].as_str() == Some(session_id)
            && status["status"].as_str() == Some("running")
        {
            // Without an identifiable owner a historical running record is
            // not proof that work still exists. Fail open like the CLI.
            let owner = if status["detached"].as_bool() == Some(true) {
                status["pid"].as_u64()
            } else {
                status["owner_pid"]
                    .as_u64()
                    .or_else(|| status["pid"].as_u64())
            };
            let Some(owner) = owner.filter(|pid| *pid > 0 && *pid <= i32::MAX as u64) else {
                continue;
            };
            // Linux exposes dead owners without coupling this small policy
            // crate to the application runtime.
            #[cfg(target_os = "linux")]
            {
                if !Path::new("/proc").join(owner.to_string()).exists() {
                    continue;
                }
            }
            #[cfg(not(target_os = "linux"))]
            let _ = owner;
            running.insert(id.clone());
        }
    }
    running.into_iter().collect()
}

/// Apply the persistent side effects of a follow-up decision.
pub fn apply_effects(home: &Path, session_id: &str, effects: TodoEffects) -> std::io::Result<()> {
    if effects.clear_gate_observations {
        match std::fs::remove_file(todo_file_path(home, session_id, TodoFile::GateObservations)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    if effects.mark_long_session_review_delivered {
        let path = todo_file_path(home, session_id, TodoFile::ReviewState);
        if let Some(mut state) = read_optional::<TodoReviewState>(&path)? {
            state.review_delivered = true;
            let tmp = path.with_extension("json.tmp");
            std::fs::write(&tmp, serde_json::to_vec(&state)?)?;
            std::fs::rename(tmp, path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
