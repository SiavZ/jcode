// Purpose: Build a task list from shell rows, provider tasks and swarm members and handle footer selection.
// Invariants: Bound status file reads, verify ownership and never regress a terminal row from stale disk data.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: chrono [runtime]
// ├── external: crossterm [runtime]
// ├── external: serde_json [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// └── crates/jcode-tui/src/tui/app/turn.rs
//! Glue for the background tasks dialog: the footer pill's ↓ selection, the
//! data snapshot (refreshed about once a second while open), entering an
//! agent and stopping a task.

use super::*;
use crate::tui::TuiState;
use crate::tui::dialog::{Dialog, ShellTask, TAIL_LINES, TasksSnapshot, task_pill};

fn plain_task_id(id: &str) -> bool {
    std::path::Path::new(id)
        .file_name()
        .and_then(|name| name.to_str())
        == Some(id)
}

fn read_owned_status(
    manager: &crate::background::BackgroundTaskManager,
    task_id: &str,
    session_id: &str,
) -> Option<crate::background::TaskStatusFile> {
    use std::io::Read;
    const STATUS_BYTES: u64 = 64 * 1024;
    let path = manager.status_path_for(task_id);
    let file = match crate::tui::dialog::open_task_file(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => {
            crate::logging::debug(&format!("Task status unavailable: {error}"));
            return None;
        }
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(STATUS_BYTES + 1).read_to_end(&mut bytes) {
        crate::logging::debug(&format!("Task status read failed: {error}"));
        return None;
    }
    if bytes.len() > STATUS_BYTES as usize {
        crate::logging::debug("Task status exceeds the dialog metadata limit");
        return None;
    }
    match serde_json::from_slice::<crate::background::TaskStatusFile>(&bytes) {
        Ok(status) if status.task_id == task_id && status.session_id == session_id => Some(status),
        Ok(_) => None,
        Err(error) => {
            crate::logging::debug(&format!("Task status is invalid: {error}"));
            None
        }
    }
}

fn shell_snapshot(
    row: &crate::tui::BackgroundTaskRow,
    session_id: &str,
    manager: Option<&crate::background::BackgroundTaskManager>,
) -> ShellTask {
    use crate::bus::BackgroundTaskStatus;
    use crate::tui::BackgroundTaskRowStatus;
    let status = manager
        .filter(|_| plain_task_id(&row.task_id))
        .and_then(|manager| read_owned_status(manager, &row.task_id, session_id));
    let state = match (row.status, status.as_ref().map(|status| &status.status)) {
        (BackgroundTaskRowStatus::Running, Some(BackgroundTaskStatus::Completed)) => {
            BackgroundTaskRowStatus::Completed
        }
        (BackgroundTaskRowStatus::Running, Some(BackgroundTaskStatus::Failed)) => {
            BackgroundTaskRowStatus::Failed
        }
        _ => row.status,
    };
    let runtime_secs = status.as_ref().and_then(|status| {
        if state != BackgroundTaskRowStatus::Running {
            return status.duration_secs.map(|seconds| seconds as u64);
        }
        match chrono::DateTime::parse_from_rfc3339(&status.started_at) {
            Ok(started) => Some(
                (chrono::Utc::now() - started.with_timezone(&chrono::Utc))
                    .num_seconds()
                    .max(0) as u64,
            ),
            Err(_) => None,
        }
    });
    let output = match (manager, &status) {
        (Some(manager), Some(_)) => {
            crate::tui::dialog::read_output_tail(&manager.output_path_for(&row.task_id), TAIL_LINES)
        }
        _ => None,
    };
    ShellTask {
        task_id: row.task_id.clone(),
        label: row.label.clone(),
        status: state,
        runtime_secs,
        exit_code: status.as_ref().and_then(|status| status.exit_code),
        error: status.and_then(|status| status.error),
        output,
    }
}

impl App {
    /// Shell rows come from this session's task events; runtime and output
    /// come from the task's status and output files, which the daemon writes
    /// on this machine.
    pub(super) fn tasks_snapshot(&self) -> TasksSnapshot {
        // SSH task IDs name files on the host, never files on this computer.
        let manager = if crate::tui::is_ssh_remote() {
            None
        } else {
            Some(crate::background::global())
        };
        let owner = super::commands::active_session_id(self);
        TasksSnapshot {
            shells: self
                .background_task_rows
                .iter()
                .filter(|row| {
                    !self
                        .task_stop
                        .native_tasks
                        .iter()
                        .any(|task| task.task_id == row.task_id)
                })
                .map(|row| shell_snapshot(row, &owner, manager))
                .collect(),
            agents: self.inline_swarm_members(),
            native: self.task_stop.native_tasks.clone(),
            taken_at: Some(Instant::now()),
        }
    }

    pub(super) fn open_tasks_dialog(&mut self) {
        self.task_pill_selected = false;
        self.dialog = Some(Dialog::tasks(self.tasks_snapshot()));
    }

    /// Called on every tick; re-reads task state once a second while open.
    pub(super) fn refresh_tasks_dialog(&mut self) -> bool {
        let stop_changed = self.poll_local_task_stop() | self.refresh_local_provider_tasks();
        if !stop_changed && !self.dialog.as_ref().is_some_and(Dialog::tasks_refresh_due) {
            return stop_changed;
        }
        let snapshot = self.tasks_snapshot();
        if let Some(dialog) = self.dialog.as_mut() {
            dialog.set_tasks(snapshot);
        }
        true
    }

    /// Claude Code's ↓ on an empty prompt: the first press selects the footer
    /// pill, a second ↓ or Enter opens the dialog, Esc or ↑ deselects, and any
    /// other key deselects and keeps its usual meaning.
    pub(super) fn handle_task_pill_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        // A paste or finished tasks leave nothing to open: the key acts as usual.
        if std::mem::take(&mut self.task_pill_selected) && self.task_pill_selectable() {
            return match code {
                KeyCode::Down | KeyCode::Enter if modifiers.is_empty() => {
                    self.open_tasks_dialog();
                    true
                }
                // Ctrl+Up and friends deselect but still reach their bindings.
                KeyCode::Esc | KeyCode::Up if modifiers.is_empty() => true,
                _ => false,
            };
        }
        // ↓ keeps scrolling a chat that is not at the bottom or a focused pane.
        if code != KeyCode::Down
            || !modifiers.is_empty()
            || self.auto_scroll_paused
            || self.pending_history_anchor.is_some()
            || self.inline_interactive_state.is_some()
            || self.diff_pane_focus
            || (self.diagram_focus && self.diagram_available())
        {
            return false;
        }
        self.task_pill_selected = self.task_pill_selectable();
        self.task_pill_selected
    }

    /// The pill can be selected only on an empty prompt while tasks run.
    pub(super) fn task_pill_selectable(&self) -> bool {
        self.input.is_empty()
            && task_pill(&self.background_task_rows, &self.inline_swarm_members()).is_some()
    }

    /// Switch to a spawned agent through the swarm panel's enter path.
    pub(super) fn enter_swarm_agent(&mut self, session_id: &str) {
        let members = self.inline_swarm_members();
        let order = crate::tui::info_widget::swarm_gallery::members_display_order(&members);
        match order.iter().position(|id| id == session_id) {
            Some(index) => {
                self.swarm_panel_selected = index;
                self.enter_selected_swarm_agent();
            }
            None => self.set_status_notice("That agent is no longer in this swarm"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_with_running_shell() -> App {
        let mut app = App::new_for_remote(None);
        app.upsert_running_background_task("bg-pill-test".into(), "sleep 40".into(), None);
        app
    }

    #[test]
    fn down_selects_the_pill_then_opens_the_dialog() {
        let mut app = app_with_running_shell();
        let none = KeyModifiers::NONE;
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        assert!(app.task_pill_selected);
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        assert!(!app.task_pill_selected);
        assert!(app.dialog.as_ref().is_some_and(Dialog::is_tasks));

        // Enter also opens; any other key deselects and keeps its meaning.
        let mut app = app_with_running_shell();
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        assert!(app.handle_task_pill_key(KeyCode::Enter, none));
        assert!(app.dialog.is_some());
        let mut app = app_with_running_shell();
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        assert!(!app.handle_task_pill_key(KeyCode::Char('a'), none));
        assert!(!app.task_pill_selected && app.dialog.is_none());
    }

    #[test]
    fn modified_up_deselects_the_pill_without_consuming_the_key() {
        let mut app = app_with_running_shell();
        assert!(app.handle_task_pill_key(KeyCode::Down, KeyModifiers::NONE));
        assert!(!app.handle_task_pill_key(KeyCode::Up, KeyModifiers::CONTROL));
        assert!(!app.task_pill_selected);
        // Plain Up still only deselects.
        assert!(app.handle_task_pill_key(KeyCode::Down, KeyModifiers::NONE));
        assert!(app.handle_task_pill_key(KeyCode::Up, KeyModifiers::NONE));
        assert!(!app.task_pill_selected);
    }

    #[test]
    fn down_keeps_its_meaning_without_tasks_a_draft_or_at_scrollback() {
        let none = KeyModifiers::NONE;
        let mut app = App::new_for_remote(None);
        assert!(!app.handle_task_pill_key(KeyCode::Down, none));
        let mut app = app_with_running_shell();
        app.input = "draft".into();
        assert!(!app.handle_task_pill_key(KeyCode::Down, none));
        let mut app = app_with_running_shell();
        app.auto_scroll_paused = true;
        assert!(!app.handle_task_pill_key(KeyCode::Down, none));
        assert!(!app.task_pill_selected);
    }

    #[test]
    fn down_scrolls_a_focused_pane_instead_of_selecting_the_pill() {
        let mut app = app_with_running_shell();
        app.diff_pane_focus = true;
        assert!(!app.handle_task_pill_key(KeyCode::Down, KeyModifiers::NONE));
        assert!(!app.task_pill_selected);
    }

    #[test]
    fn enter_after_a_paste_or_when_tasks_end_does_not_open_the_dialog() {
        let none = KeyModifiers::NONE;
        let mut app = app_with_running_shell();
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        app.input = "pasted text".into();
        assert!(!crate::tui::TuiState::task_pill_selected(&app));
        assert!(!app.handle_task_pill_key(KeyCode::Enter, none));
        assert!(app.dialog.is_none());

        let mut app = app_with_running_shell();
        assert!(app.handle_task_pill_key(KeyCode::Down, none));
        app.background_task_rows.clear();
        assert!(!crate::tui::TuiState::task_pill_selected(&app));
        assert!(!app.handle_task_pill_key(KeyCode::Enter, none));
        assert!(app.dialog.is_none());
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    fn status(id: &str, owner: &str) -> serde_json::Value {
        serde_json::json!({"task_id":id,"tool_name":"bash","session_id":owner,"status":"completed",
        "exit_code":0,"error":null,"started_at":"2026-01-01T00:00:00Z","completed_at":null,"duration_secs":12.0})
    }

    fn row(id: &str) -> crate::tui::BackgroundTaskRow {
        crate::tui::BackgroundTaskRow {
            task_id: id.into(),
            label: "command".into(),
            percent: None,
            status: crate::tui::BackgroundTaskRowStatus::Running,
            completed_at: None,
        }
    }

    #[test]
    fn tasks_dialog_status_requires_matching_owner_and_valid_bounded_metadata() {
        let home = tempfile::tempdir().unwrap();
        let manager =
            crate::background::BackgroundTaskManager::with_output_dir(home.path().to_path_buf());
        let item = row("read-task");
        let path = manager.status_path_for(&item.task_id);
        std::fs::write(manager.output_path_for(&item.task_id), "owned output").unwrap();
        for value in [
            status("other-id", "owner"),
            status("read-task", "other-owner"),
        ] {
            std::fs::write(&path, value.to_string()).unwrap();
            let snapshot = shell_snapshot(&item, "owner", Some(&manager));
            assert!(snapshot.output.is_none());
            assert_eq!(
                snapshot.status,
                crate::tui::BackgroundTaskRowStatus::Running
            );
        }
        std::fs::write(&path, status("read-task", "owner").to_string()).unwrap();
        let snapshot = shell_snapshot(&item, "owner", Some(&manager));
        assert_eq!(snapshot.output.unwrap(), ["owned output"]);
        assert_eq!(snapshot.runtime_secs, Some(12));
        assert_eq!(snapshot.exit_code, Some(0));
        assert_eq!(
            snapshot.status,
            crate::tui::BackgroundTaskRowStatus::Completed
        );
        for bytes in [
            "{broken".into(),
            format!("{}{}", " ".repeat(64 * 1024), status("read-task", "owner")),
        ] {
            std::fs::write(&path, bytes).unwrap();
            assert!(
                shell_snapshot(&item, "owner", Some(&manager))
                    .output
                    .is_none()
            );
        }
        assert!(!plain_task_id("../read-task"));
        assert!(!plain_task_id("/read-task"));
        assert!(!plain_task_id("."));
        assert!(
            shell_snapshot(&row("../read-task"), "owner", Some(&manager))
                .output
                .is_none()
        );
    }

    #[test]
    fn tasks_dialog_terminal_row_never_regresses_from_old_status_file() {
        let home = tempfile::tempdir().unwrap();
        let manager =
            crate::background::BackgroundTaskManager::with_output_dir(home.path().to_path_buf());
        let mut item = row("old-status");
        item.status = crate::tui::BackgroundTaskRowStatus::Failed;
        let mut value = status(&item.task_id, "owner");
        value["status"] = "running".into();
        std::fs::write(manager.status_path_for(&item.task_id), value.to_string()).unwrap();
        assert_eq!(
            shell_snapshot(&item, "owner", Some(&manager)).status,
            crate::tui::BackgroundTaskRowStatus::Failed
        );
    }
}
