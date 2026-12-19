// Purpose: Load the active session's todos, keep the incomplete ones and build the actionable poke message.
// Invariants: Completed and cancelled todos never count as incomplete, and a todo file that fails to load counts as no todos.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/poke/todos.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/commands/context.rs
use super::*;

pub(in crate::tui::app) fn poke_todos(app: &App) -> Vec<crate::todo::TodoItem> {
    crate::todo::load_todos(&active_session_id(app)).unwrap_or_else(|_| Vec::new())
}

pub(in crate::tui::app) fn is_incomplete_poke_todo(todo: &crate::todo::TodoItem) -> bool {
    todo.status != "completed" && todo.status != "cancelled"
}

pub(in crate::tui::app) fn incomplete_poke_todos(app: &App) -> Vec<crate::todo::TodoItem> {
    poke_todos(app)
        .into_iter()
        .filter(is_incomplete_poke_todo)
        .collect()
}

pub(in crate::tui::app) fn build_poke_message(incomplete: &[crate::todo::TodoItem]) -> String {
    crate::todo::build_actionable_poke_message(incomplete)
}
