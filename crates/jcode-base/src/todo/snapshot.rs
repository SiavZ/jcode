// Purpose: Resolve session state paths and read todo lists and plans for mobile sync, titles and picker summaries.
// Invariants: Propagate damaged mobile reads so they cannot erase a good remote copy and retain tolerant local summary defaults.
// Outbound module/file tree:
// crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/store.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/end_to_end.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_name_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_pause_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_tests/completion.rs
// ├── crates/jcode-base/src/recent_session_index.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/todo/lane_sync_tests.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-base/src/todo/persistence/tests.rs
// ├── crates/jcode-base/src/todo_native_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_context_report.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
use crate::storage;
use anyhow::Result;
use std::path::PathBuf;

use jcode_todo_policy::*;

use jcode_todo_policy::store::{TodoFile, todo_file_path};

pub(super) fn todo_state_path(session_id: &str, file: TodoFile) -> Result<PathBuf> {
    Ok(todo_file_path(&storage::jcode_dir()?, session_id, file))
}

pub fn load_todos(session_id: &str) -> Result<Vec<TodoItem>> {
    let path = todo_path(session_id)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    storage::read_json(&path).or_else(|_| Ok(Vec::new()))
}

pub fn todos_exist(session_id: &str) -> Result<bool> {
    Ok(todo_path(session_id)?.exists())
}

pub(crate) fn todo_path(session_id: &str) -> Result<PathBuf> {
    todo_state_path(session_id, TodoFile::Todos)
}

/// Summary of a session's persisted todo state for picker display and search.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SessionTodoSummary {
    pub title: Option<String>,
    pub user_intention: Option<String>,
    pub todo_statuses: Vec<String>,
}

/// Load todo state for a session once and derive its title hint, user intention,
/// and non-cancelled todo statuses.
pub fn load_session_todo_summary(session_id: &str) -> SessionTodoSummary {
    // Picker summaries retain whichever half of the session is readable.
    let todos = load_todos(session_id).unwrap_or_else(|_| Vec::new());
    let plan = load_plan(session_id).unwrap_or_else(|_| TodoPlan::default());
    let title = derive_session_title(&todos, &plan);
    let user_intention = plan
        .user_intention
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let todo_statuses = todos
        .into_iter()
        .filter(|todo| !todo_status_is_cancelled(&todo.status))
        .map(|todo| todo.status)
        .collect();
    SessionTodoSummary {
        title,
        user_intention,
        todo_statuses,
    }
}

/// Load todo state for a session and derive its best title hint.
pub fn load_session_title(session_id: &str) -> Option<String> {
    let Ok(todos) = load_todos(session_id) else {
        return None;
    };
    let plan = load_plan(session_id).unwrap_or_else(|_| TodoPlan::default());
    derive_session_title(&todos, &plan)
}

/// The plan-level intent assessment lives in its own file beside the todo list
/// and per-group goals, so each format stays independently readable.
pub fn load_plan(session_id: &str) -> Result<TodoPlan> {
    let path = plan_path(session_id)?;
    if !path.exists() {
        return Ok(TodoPlan::default());
    }
    storage::read_json(&path).or_else(|_| Ok(TodoPlan::default()))
}

pub(crate) fn plan_path(session_id: &str) -> Result<PathBuf> {
    todo_state_path(session_id, TodoFile::Plan)
}
