// Purpose: Reconcile running jobs, progress rows and todo dependencies for automatic follow-ups.
// Invariants: Respect session ownership and keep live tasks visible while expiring completed rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/message/notifications.rs
// ├── crates/jcode-base/src/message/parsing.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke/todos.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// └── external: serde_json [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) fn background_task_rows_ref(&self) -> &[crate::tui::BackgroundTaskRow] {
        &self.background_task_rows
    }

    /// Todos awaiting user authorization and live waits suppress automatic
    /// continuations, as does a goal declared impossible to complete.
    /// Disk state survives a TUI reload and overrides stale retained UI rows.
    pub(in crate::tui::app) fn todo_is_paused_for_auto_followup(
        &self,
        todo: &crate::todo::TodoItem,
    ) -> bool {
        let session_id = self
            .remote_session_id
            .as_deref()
            .unwrap_or(&self.session.id);
        crate::todo::todo_requires_user_auth(todo)
            || todo.assigned_to.as_deref().is_some_and(|assigned| {
                assigned != session_id
                    && self.remote_swarm_members.iter().any(|member| {
                        member.session_id == assigned
                            && jcode_tui_render::swarm_gallery::is_active_status(&member.status)
                    })
            })
            || crate::todo::todo_goal_cannot_complete(
                todo,
                &crate::todo::load_goals(session_id).unwrap_or_default(),
            )
            || crate::todo::todo_waits_on_running_task(todo, |task_id| {
                self.running_todo_await_dependency(task_id)
                    || self.running_todo_background_dependency(task_id).is_some()
            })
    }

    pub(in crate::tui::app) fn running_todo_await_dependency(&self, task_id: &str) -> bool {
        let session_id = self
            .remote_session_id
            .as_deref()
            .unwrap_or(&self.session.id);
        crate::todo::await_dependency::running(&crate::storage::runtime_dir(), task_id, session_id)
    }

    pub(in crate::tui::app) fn running_todo_background_dependency(
        &self,
        task_id: &str,
    ) -> Option<crate::background::TaskStatusFile> {
        let session_id = self
            .remote_session_id
            .as_deref()
            .unwrap_or(&self.session.id);
        if std::path::Path::new(task_id)
            .file_name()
            .and_then(|s| s.to_str())
            != Some(task_id)
        {
            return None;
        }
        if self.background_task_rows.iter().any(|row| {
            row.task_id == task_id && row.status != crate::tui::BackgroundTaskRowStatus::Running
        }) {
            return None;
        }
        let bytes = match std::fs::read(crate::background::global().status_path_for(task_id)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) => {
                crate::logging::warn(&format!(
                    "Cannot read background dependency status: {error}"
                ));
                return None;
            }
        };
        let status: crate::background::TaskStatusFile = match serde_json::from_slice(&bytes) {
            Ok(status) => status,
            Err(error) => {
                crate::logging::warn(&format!("Invalid background dependency status: {error}"));
                return None;
            }
        };
        (status.task_id == task_id && running_background_status_for(&status, session_id))
            .then_some(status)
    }

    /// A client that reattaches missed the completions of tasks it showed.
    /// Reconcile its running rows with the status files the daemon writes on
    /// this machine; one whose file is gone (cleaned up) no longer runs.
    pub(in crate::tui::app) fn reconcile_running_background_tasks(&mut self, session_id: &str) {
        // A remote daemon's status files are not on this machine; a missing
        // file proves nothing there, so keep rows as the events left them.
        if crate::tui::is_ssh_remote() {
            return;
        }
        let mut gone = Vec::new();
        let mut finished = Vec::new();
        for row in &self.background_task_rows {
            // Only a bare id names a status file.
            if row.status != crate::tui::BackgroundTaskRowStatus::Running
                || std::path::Path::new(&row.task_id).file_name()
                    != Some(std::ffi::OsStr::new(&row.task_id))
            {
                continue;
            }
            let path = crate::background::global().status_path_for(&row.task_id);
            match std::fs::read(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    gone.push(row.task_id.clone());
                }
                Ok(bytes) => {
                    if let Ok(status) =
                        serde_json::from_slice::<crate::background::TaskStatusFile>(&bytes)
                        && status.session_id == session_id
                        && !running_background_status_for(&status, session_id)
                    {
                        finished.push(status);
                    }
                }
                Err(_) => {}
            }
        }
        // Its result is unknown, so drop the row rather than guess one.
        self.background_task_rows
            .retain(|row| !gone.contains(&row.task_id));
        for status in finished {
            let label = crate::message::background_task_display_label(
                &status.tool_name,
                status.display_name.as_deref(),
            );
            let row_status = if status.status == crate::bus::BackgroundTaskStatus::Completed {
                crate::tui::BackgroundTaskRowStatus::Completed
            } else {
                crate::tui::BackgroundTaskRowStatus::Failed
            };
            self.finish_background_task(status.task_id, label, row_status);
        }
    }

    /// A client that attaches after a task started never saw its start event.
    /// Seed rows for the session's running tasks from the status files the
    /// daemon writes on this machine, as the tasks dialog already reads.
    pub(in crate::tui::app) fn seed_running_background_tasks(&mut self, session_id: &str) {
        // `status_path_for("")` is `<task dir>/.status.json`.
        let status_path = crate::background::global().status_path_for("");
        let Some(Ok(entries)) = status_path.parent().map(std::fs::read_dir) else {
            return;
        };
        let mut running: Vec<crate::background::TaskStatusFile> = entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".status.json"))
            })
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            // The directory holds every session's tasks; parse only this one's.
            .filter(|content| content.contains(session_id))
            .filter_map(|content| serde_json::from_str(&content).ok())
            .filter(|status| running_background_status_for(status, session_id))
            .collect();
        running.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        for status in running {
            if self
                .background_task_rows
                .iter()
                .any(|row| row.task_id == status.task_id)
            {
                continue;
            }
            let label = crate::message::background_task_display_label(
                &status.tool_name,
                status.display_name.as_deref(),
            );
            let percent = status.progress.and_then(|progress| progress.percent);
            self.upsert_running_background_task(status.task_id, label, percent);
        }
    }

    pub(in crate::tui::app) fn all_open_todos_are_paused(&self) -> bool {
        let open = super::super::commands::incomplete_poke_todos(self);
        !open.is_empty()
            && open
                .iter()
                .all(|todo| self.todo_is_paused_for_auto_followup(todo))
    }

    /// Drop the oldest finished rows past the cap; running rows always stay,
    /// since the pill counts them and `/tasks` stops them.
    fn retain_latest_background_tasks(&mut self) {
        const MAX_TRACKED_BACKGROUND_TASKS: usize = 8;
        let mut excess = self
            .background_task_rows
            .len()
            .saturating_sub(MAX_TRACKED_BACKGROUND_TASKS);
        self.background_task_rows.retain(|row| {
            let evict = excess > 0 && row.status != crate::tui::BackgroundTaskRowStatus::Running;
            excess -= usize::from(evict);
            !evict
        });
    }

    pub(in crate::tui::app) fn upsert_running_background_task(
        &mut self,
        task_id: String,
        label: String,
        percent: Option<f32>,
    ) {
        if let Some(index) = self
            .background_task_rows
            .iter()
            .position(|task| task.task_id == task_id)
        {
            let mut task = self.background_task_rows.remove(index);
            task.label = label;
            // Output parsers can alternate between determinate updates (for
            // example `42%`) and phase-only updates (`Compiling foo`).  A
            // phase-only update must not erase the last useful percentage,
            // otherwise the pinned progress bar jumps back to zero until the
            // task completes at 100%.
            if percent.is_some() || task.percent.is_none() {
                task.percent = percent;
            }
            task.status = crate::tui::BackgroundTaskRowStatus::Running;
            task.completed_at = None;
            self.background_task_rows.push(task);
            return;
        }
        self.background_task_rows
            .push(crate::tui::BackgroundTaskRow {
                task_id,
                label,
                percent,
                status: crate::tui::BackgroundTaskRowStatus::Running,
                completed_at: None,
            });
        self.retain_latest_background_tasks();
    }

    pub(in crate::tui::app) fn upsert_running_background_task_progress(
        &mut self,
        content: &str,
    ) -> bool {
        let Some(progress) =
            crate::message::parse_background_task_progress_notification_markdown(content)
        else {
            return false;
        };
        let label = crate::message::background_task_display_label(
            &progress.tool_name,
            progress.display_name.as_deref(),
        );
        self.upsert_running_background_task(progress.task_id, label, progress.percent);
        true
    }

    pub(in crate::tui::app) fn upsert_running_background_task_started(
        &mut self,
        content: &str,
    ) -> bool {
        let Some(started) =
            crate::message::parse_background_task_started_notification_markdown(content)
        else {
            return false;
        };
        self.upsert_running_background_task(started.task_id, started.label, None);
        true
    }

    pub(in crate::tui::app) fn finish_background_task(
        &mut self,
        task_id: String,
        label: String,
        status: crate::tui::BackgroundTaskRowStatus,
    ) {
        if let Some(index) = self
            .background_task_rows
            .iter()
            .position(|task| task.task_id == task_id)
        {
            let mut task = self.background_task_rows.remove(index);
            task.label = label;
            task.status = status;
            task.completed_at = (status == crate::tui::BackgroundTaskRowStatus::Completed)
                .then(std::time::Instant::now);
            if status == crate::tui::BackgroundTaskRowStatus::Completed {
                task.percent = Some(100.0);
            }
            self.background_task_rows.push(task);
            self.retain_latest_background_tasks();
            return;
        }
        self.background_task_rows
            .push(crate::tui::BackgroundTaskRow {
                task_id,
                label,
                percent: (status == crate::tui::BackgroundTaskRowStatus::Completed)
                    .then_some(100.0),
                status,
                completed_at: (status == crate::tui::BackgroundTaskRowStatus::Completed)
                    .then(std::time::Instant::now),
            });
        self.retain_latest_background_tasks();
    }

    /// Successful tasks are useful as short-lived confirmation, but should not
    /// permanently consume the background widget's limited space. Failures stay
    /// until acted on, and running tasks always stay visible.
    pub(in crate::tui::app) fn prune_irrelevant_background_tasks(&mut self) -> bool {
        const COMPLETED_TASK_VISIBILITY: std::time::Duration = std::time::Duration::from_secs(12);
        let now = std::time::Instant::now();
        let previous_len = self.background_task_rows.len();
        self.background_task_rows.retain(|task| {
            task.completed_at.is_none_or(|completed_at| {
                now.saturating_duration_since(completed_at) < COMPLETED_TASK_VISIBILITY
            })
        });
        self.background_task_rows.len() != previous_len
    }
}
