// Purpose: Manage local task workers and remote stop and refresh requests for the active session.
// Invariants: Reject overlapping stops, discard stale controls on reconnect and scope snapshots to their owner.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/state.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// └── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
//! correlate Tasks stop results and keep pending work owned by its session.
use super::*;
mod replies;
use crate::protocol::ServerEvent;
use crate::tui::backend;
use crate::tui::dialog::TaskTarget;

mod state;
pub(super) use state::TaskStopState;

impl App {
    fn task_stop_status(&mut self, message: impl Into<String>) {
        let message = crate::tui::dialog::single_line(&message.into());
        if let Some(dialog) = self.dialog.as_mut().filter(|dialog| dialog.is_tasks()) {
            dialog.set_status(Some(message));
        } else {
            self.set_status_notice(message);
        }
        self.request_full_repaint();
    }

    pub(super) fn tasks_session_changed(&mut self, session_id: &str) {
        if self
            .remote_session_id
            .as_deref()
            .is_some_and(|current| current != session_id)
        {
            self.task_stop = Default::default();
            self.task_pill_selected = false;
            if self.dialog.as_ref().is_some_and(|dialog| dialog.is_tasks()) {
                self.dialog = None;
            }
        }
    }

    pub(super) fn reset_tasks_connection(&mut self) {
        self.task_stop.native_pending = None;
        self.task_stop.native_refresh = None;
        self.task_stop.native_tasks.clear();
        if self.task_stop.pending.take().is_some() {
            self.task_stop_status(
                "Connection lost before stop confirmation; check the task after reconnecting",
            );
        }
    }

    pub(super) fn poll_local_task_stop(&mut self) -> bool {
        let Some((owner, receiver)) = &self.task_stop.local else {
            return false;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("Task stop worker disconnected".into())
            }
        };
        let same_session = super::commands::active_session_id(self) == *owner;
        self.task_stop.local = None;
        if same_session {
            self.task_stop_status(match result {
                Ok(()) => "Stop requested; waiting for task status".into(),
                Err(error) => format!("Could not stop: {error}"),
            });
        }
        true
    }

    pub(super) fn stop_task_offline(&mut self, target: TaskTarget) {
        if self.is_remote {
            self.task_stop_status("Not connected to the jcode server");
            return;
        }
        if matches!(target, TaskTarget::Agent(_)) {
            self.task_stop_status("Connect to the server before stopping a swarm agent");
            return;
        }
        if self.task_stop.local.is_some() {
            self.task_stop_status("Wait for the current stop request");
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.task_stop_status("Task stopping is unavailable outside the client runtime");
            return;
        };
        let owner = super::commands::active_session_id(self);
        let provider = self.provider.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        self.task_stop.local = Some((owner.clone(), receiver));
        handle.spawn(async move {
            let result = match target {
                TaskTarget::Provider(id, run) => provider
                    .stop_native_task(&id, &run)
                    .await
                    .map_err(|error| error.to_string()),
                TaskTarget::Shell(task_id) => crate::background::global()
                    .cancel_for_session(&task_id, &owner)
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|owned| {
                        if owned {
                            Ok(())
                        } else {
                            Err("Task does not belong to this session or has finished".into())
                        }
                    }),
                TaskTarget::Agent(_) => unreachable!(),
            };
            if sender.send(result).is_err() {
                crate::logging::debug("Task stop result no longer has a client");
            }
        });
    }

    pub(super) fn refresh_local_provider_tasks(&mut self) -> bool {
        if self.is_remote {
            return false;
        }
        let mut changed = false;
        let owner = super::commands::active_session_id(self);
        if self.task_stop.native_owner.as_deref() != Some(owner.as_str()) {
            self.task_stop.native_tasks.clear();
            self.task_stop.local_native = None;
            self.task_stop.native_refresh = None;
            self.task_stop.native_owner = Some(owner);
            changed = true;
        }
        let response = self
            .task_stop
            .local_native
            .as_ref()
            .and_then(|(owner, receiver)| match receiver.try_recv() {
                Ok(result) => Some((owner.clone(), result)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some((
                    owner.clone(),
                    Err("Task snapshot worker disconnected".into()),
                )),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some((owner, result)) = response {
            self.task_stop.local_native = None;
            if !self.is_remote && owner == super::commands::active_session_id(self) {
                match result {
                    Ok(tasks) => self.task_stop.native_tasks = tasks,
                    Err(error) => {
                        self.task_stop_status(format!("Could not refresh tasks: {error}"))
                    }
                }
                changed = true;
            }
        }
        if self.is_remote
            || (!self.dialog.as_ref().is_some_and(|dialog| dialog.is_tasks())
                && !self.background_task_rows.iter().any(|row| {
                    ["subagent:", "workflow:", "teammate:"]
                        .iter()
                        .any(|prefix| row.label.starts_with(prefix))
                }))
            || self.task_stop.local_native.is_some()
            || self
                .task_stop
                .native_refresh
                .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1))
        {
            return changed;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let owner = super::commands::active_session_id(self);
            let provider = self.provider.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            self.task_stop.local_native = Some((owner, receiver));
            self.task_stop.native_refresh = Some(Instant::now());
            handle.spawn(async move {
                let result = provider
                    .native_tasks()
                    .await
                    .map_err(|error| error.to_string());
                if sender.send(result).is_err() {
                    crate::logging::debug("Task snapshot no longer has a client");
                }
            });
        }
        changed
    }
}

pub(super) async fn refresh_provider_tasks(app: &mut App, remote: &mut backend::RemoteConnection) {
    if (!app.dialog.as_ref().is_some_and(|dialog| dialog.is_tasks())
        && !app.background_task_rows.iter().any(|row| {
            ["subagent:", "workflow:", "teammate:"]
                .iter()
                .any(|prefix| row.label.starts_with(prefix))
        }))
        || app.task_stop.native_pending.is_some()
        || app
            .task_stop
            .native_refresh
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1))
    {
        return;
    }
    app.task_stop.native_refresh = Some(Instant::now());
    match remote.runtime_command("provider_tasks", vec![]).await {
        Ok(id) => {
            remote.finish_runtime_command(id);
            app.task_stop.native_pending = Some(id);
        }
        Err(error) => app.task_stop_status(format!("Could not refresh tasks: {error}")),
    }
}

pub(super) async fn stop_task_remote(
    app: &mut App,
    remote: &mut backend::RemoteConnection,
    target: TaskTarget,
) {
    if app.task_stop.pending.is_some() {
        app.task_stop_status("Wait for the current stop request");
        return;
    }
    let sent = match target {
        TaskTarget::Shell(id) => remote.runtime_command("background_cancel", vec![id]).await,
        TaskTarget::Agent(id) => remote.stop_swarm_member(id).await,
        TaskTarget::Provider(id, run) => {
            remote
                .runtime_command("provider_tasks", vec!["stop".into(), id, run])
                .await
        }
    };
    match sent {
        Ok(id) => {
            remote.finish_runtime_command(id);
            app.task_stop.pending = Some(id);
        }
        Err(error) => app.task_stop_status(format!("Could not stop: {error}")),
    }
}

#[cfg(test)]
mod tests;
