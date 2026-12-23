// Purpose: Read todos and goals for a run and describe what is actionable or blocked.
// Invariants: A load error is logged and read as an empty list.
// Outbound module/file tree:
// src/cli/commands/todo_followup/todo_state.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// └── external: std [runtime]
use std::collections::BTreeSet;

pub(super) fn run_todos(session_id: &str) -> Vec<crate::todo::TodoItem> {
    match crate::todo::load_todos(session_id) {
        Ok(todos) => todos,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load headless todos for {session_id}: {error}"
            ));
            Vec::new()
        }
    }
}

pub(super) fn run_task_is_waitable(
    task: &crate::background::TaskStatusFile,
    session_id: &str,
) -> bool {
    task.session_id == session_id
        && task.status == crate::bus::BackgroundTaskStatus::Running
        // Old status files without an identifiable owner cannot be reconciled
        // by the manager. Do not let a stale file hold a headless run forever.
        && if task.detached {
            task.pid.is_some()
        } else {
            task.owner_pid.is_some()
        }
}

pub(in crate::cli::commands) fn run_actionable_todos(
    todos: &[crate::todo::TodoItem],
    tasks: &[crate::background::TaskStatusFile],
    session_id: &str,
) -> Vec<crate::todo::TodoItem> {
    let goals = run_goals(session_id);
    todos
        .iter()
        .filter(|todo| {
            !crate::todo::is_incomplete_todo(todo)
                || (!crate::todo::todo_requires_user_auth(todo)
                    && !crate::todo::todo_goal_cannot_complete(todo, &goals)
                    && !crate::todo::todo_waits_on_running_task(todo, |id| {
                        crate::todo::await_dependency::running(
                            &crate::storage::runtime_dir(),
                            id,
                            session_id,
                        ) || tasks.iter().any(|task| {
                            task.task_id == id && run_task_is_waitable(task, session_id)
                        })
                    }))
        })
        .cloned()
        .collect()
}

pub(in crate::cli::commands) fn run_actionable_poke_message(
    message: String,
    todos: &[crate::todo::TodoItem],
    actionable: &[crate::todo::TodoItem],
) -> String {
    // Any paused or abandoned work means the generic count would overstate
    // what is actionable, so name the actionable subset instead.
    if actionable
        .iter()
        .filter(|todo| crate::todo::is_incomplete_todo(todo))
        .count()
        != todos
            .iter()
            .filter(|todo| crate::todo::is_incomplete_todo(todo))
            .count()
        || todos.iter().any(|todo| !todo.waiting_on.is_empty())
    {
        let incomplete: Vec<_> = actionable
            .iter()
            .filter(|todo| crate::todo::is_incomplete_todo(todo))
            .cloned()
            .collect();
        return crate::todo::build_actionable_poke_message(&incomplete);
    }
    message
}

pub(super) fn run_goals(session_id: &str) -> Vec<crate::todo::TodoGoal> {
    match crate::todo::load_goals(session_id) {
        Ok(goals) => goals,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load headless goals for {session_id}: {error}"
            ));
            Vec::new()
        }
    }
}

pub(in crate::cli::commands) fn run_user_auth_notice(
    todos: &[crate::todo::TodoItem],
) -> Option<String> {
    let blockers: Vec<_> = todos
        .iter()
        .filter(|todo| crate::todo::todo_requires_user_auth(todo))
        .filter_map(|todo| {
            todo.requires_user_auth
                .as_ref()
                .map(|blocker| format!("{}: {}", todo.id, blocker.reason))
        })
        .collect();
    (!blockers.is_empty()).then(|| format!("✋ Needs your login.\n{}", blockers.join("\n")))
}

/// Why a headless run stopped with unfinished work nobody is waiting on a
/// task for: the user must authorize it, or its goal was declared impossible.
pub(in crate::cli::commands) fn run_blocked_notice(
    todos: &[crate::todo::TodoItem],
    goals: &[crate::todo::TodoGoal],
) -> Option<String> {
    let notices: Vec<_> = [
        run_user_auth_notice(todos),
        run_cannot_complete_notice(todos, goals),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!notices.is_empty()).then(|| notices.join("\n"))
}

pub(in crate::cli::commands) fn run_cannot_complete_notice(
    todos: &[crate::todo::TodoItem],
    goals: &[crate::todo::TodoGoal],
) -> Option<String> {
    let reasons: BTreeSet<&str> = todos
        .iter()
        .filter(|todo| crate::todo::is_incomplete_todo(todo))
        .filter_map(|todo| crate::todo::todo_cannot_complete_reason(todo, goals))
        .collect();
    (!reasons.is_empty()).then(|| {
        format!(
            "Goal cannot be completed. Its unfinished todos were left as they are.\n{}",
            reasons.into_iter().collect::<Vec<_>>().join("\n")
        )
    })
}
