// Purpose: Correlate provider snapshots and stop results with pending control requests.
// Invariants: Only matching replies update the task dialog and a stop acknowledgement leaves chat completion untouched.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// └── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_task_stop_event(&mut self, event: &ServerEvent) -> bool {
        if self.task_stop.native_pending.is_some() {
            let response = match event {
                ServerEvent::RuntimeCommandResult { id, data, .. } => Some((*id, Ok(data))),
                ServerEvent::Error { id, message, .. } => Some((*id, Err(message.as_str()))),
                _ => None,
            };
            if let Some((id, response)) = response
                && self.task_stop.native_pending == Some(id)
            {
                self.task_stop.native_pending = None;
                self.task_stop.native_tasks = match response {
                    Ok(data) => match serde_json::from_value(data.clone()) {
                        Ok(tasks) => tasks,
                        Err(error) => {
                            self.task_stop_status(format!("Invalid task snapshot: {error}"));
                            return true;
                        }
                    },
                    Err(error) => {
                        self.task_stop_status(format!("Could not refresh tasks: {error}"));
                        return true;
                    }
                };
                let snapshot = self.tasks_snapshot();
                if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_tasks()) {
                    dialog.set_tasks(snapshot);
                }
                return true;
            }
        }

        let (id, result) = match event {
            ServerEvent::Error { id, message, .. } => (*id, Err(message.as_str())),
            ServerEvent::Done { id } | ServerEvent::RuntimeCommandResult { id, .. } => {
                (*id, Ok(()))
            }
            _ => return false,
        };
        if self.task_stop.pending != Some(id) {
            return false;
        }
        self.task_stop.pending = None;
        self.task_stop_status(match result {
            Ok(()) => "Stop requested; waiting for task status".into(),
            Err(error) => format!("Could not stop: {error}"),
        });
        true
    }
}
