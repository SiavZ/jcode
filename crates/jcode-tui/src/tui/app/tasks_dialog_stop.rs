//! Purpose: correlate Tasks stop results and keep pending work owned by its session.
use super::*;
use crate::protocol::ServerEvent;
use crate::tui::backend;
use crate::tui::dialog::TaskTarget;

#[derive(Default)]
pub(super) struct TaskStopState {
    pending: Option<u64>,
    local: Option<(String, std::sync::mpsc::Receiver<Result<(), String>>)>,
}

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
        let TaskTarget::Shell(task_id) = target else {
            self.task_stop_status("Connect to the server before stopping an agent");
            return;
        };
        if self.task_stop.local.is_some() {
            self.task_stop_status("Wait for the current stop request");
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            self.task_stop_status("Task stopping is unavailable outside the client runtime");
            return;
        };
        let owner = super::commands::active_session_id(self);
        let (sender, receiver) = std::sync::mpsc::channel();
        self.task_stop.local = Some((owner.clone(), receiver));
        handle.spawn(async move {
            let result = crate::background::global()
                .cancel_for_session(&task_id, &owner)
                .await
                .map_err(|error| error.to_string())
                .and_then(|owned| {
                    if owned {
                        Ok(())
                    } else {
                        Err("Task does not belong to this session or has finished".into())
                    }
                });
            if sender.send(result).is_err() {
                crate::logging::debug("Task stop result no longer has a client");
            }
        });
    }

    pub(super) fn handle_task_stop_event(&mut self, event: &ServerEvent) -> bool {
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
mod tests {
    use super::*;
    #[test]
    fn retained_tasks_stop_ignores_ack_and_stale_terminal_without_settling_a_chat_turn() {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        app.current_message_id = Some(77);
        app.task_stop.pending = Some(12);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let _guard = runtime.enter();
        let mut remote = backend::RemoteConnection::dummy();
        app.handle_server_event(ServerEvent::Ack { id: 12 }, &mut remote);
        assert_eq!(app.task_stop.pending, Some(12));
        app.handle_server_event(ServerEvent::Done { id: 11 }, &mut remote);
        assert_eq!(app.task_stop.pending, Some(12));
        app.handle_server_event(ServerEvent::Done { id: 12 }, &mut remote);
        assert!(app.task_stop.pending.is_none());
        assert_eq!(app.current_message_id, Some(77));
        assert!(app.is_processing);
        app.task_stop.pending = Some(13);
        app.reset_tasks_connection();
        assert!(app.task_stop.pending.is_none());
        assert!(
            app.status_notice
                .as_ref()
                .is_some_and(|(message, _)| message.contains("Connection lost"))
        );
    }
}
