//! Purpose: correlate Tasks stop results and keep pending work owned by its session.
use super::*;
use crate::protocol::ServerEvent;
use crate::tui::backend;
use crate::tui::dialog::TaskTarget;

type NativeTaskSnapshotReply = Result<Vec<jcode_provider_core::ProviderTask>, String>;

#[derive(Default)]
pub(super) struct TaskStopState {
    pub(super) native_tasks: Vec<jcode_provider_core::ProviderTask>,
    native_pending: Option<u64>,
    native_refresh: Option<Instant>,
    native_owner: Option<String>,
    local_native: Option<(String, std::sync::mpsc::Receiver<NativeTaskSnapshotReply>)>,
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

    pub(super) fn handle_task_stop_event(&mut self, event: &ServerEvent) -> bool {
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
mod tests {
    use super::*;

    #[derive(Clone)]
    struct NativeProvider(std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>);

    #[async_trait::async_trait]
    impl crate::provider::Provider for NativeProvider {
        async fn complete(
            &self,
            _: &[crate::message::Message],
            _: &[crate::message::ToolDefinition],
            _: &str,
            _: Option<&str>,
        ) -> anyhow::Result<crate::provider::EventStream> {
            anyhow::bail!("This test must not start a parent turn")
        }
        fn name(&self) -> &str {
            "native-task-test"
        }
        fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
            std::sync::Arc::new(self.clone())
        }
        async fn native_tasks(&self) -> anyhow::Result<Vec<jcode_provider_core::ProviderTask>> {
            Ok(vec![jcode_provider_core::ProviderTask {
                task_id: "native".into(),
                run_id: "01".into(),
                description: "Review".into(),
                kind: "local_agent".into(),
                status: "running".into(),
                output: "Findings".into(),
            }])
        }
        async fn stop_native_task(&self, id: &str, run: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().push((id.into(), run.into()));
            Ok(())
        }
    }

    #[test]
    fn standalone_tui_refreshes_and_stops_native_tasks_without_settling_parent() {
        let mut app = crate::tui::app::tests::create_test_app();
        let stops = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        app.provider = std::sync::Arc::new(NativeProvider(stops.clone()));
        app.is_remote = false;
        app.is_processing = true;
        app.current_message_id = Some(77);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            app.upsert_running_background_task("native".into(), "subagent: Review".into(), None);
            app.refresh_tasks_dialog();
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while app.task_stop.native_tasks.is_empty() {
                    tokio::task::yield_now().await;
                    app.refresh_tasks_dialog();
                }
            })
            .await
            .unwrap();
            assert_eq!(app.task_stop.native_tasks[0].output, "Findings");
            assert!(app.dialog.is_none());
            app.open_tasks_dialog();
            app.stop_task_offline(TaskTarget::Provider("native".into(), "01".into()));
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while app.task_stop.local.is_some() {
                    tokio::task::yield_now().await;
                    app.poll_local_task_stop();
                }
            })
            .await
            .unwrap();
            assert_eq!(*stops.lock().unwrap(), [("native".into(), "01".into())]);
            assert!(app.is_processing);
            assert_eq!(app.current_message_id, Some(77));
            app.dialog = None;
            app.task_stop.native_refresh = None;
            app.refresh_tasks_dialog();
            assert!(app.task_stop.local_native.is_some());
            app.session.id = "another-local-session".into();
            app.background_task_rows.clear();
            app.refresh_tasks_dialog();
            assert!(app.task_stop.native_tasks.is_empty());
            assert!(app.task_stop.local_native.is_none());
        });
    }

    #[test]
    fn provider_snapshot_replies_are_scoped_and_reconnect_discards_old_controls() {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        app.current_message_id = Some(77);
        app.task_stop.native_pending = Some(12);
        let tasks = serde_json::json!([{"task_id":"native","run_id":"01","description":"Review",
            "kind":"local_agent","status":"running","output":"Findings"}]);
        let reply = |id| ServerEvent::RuntimeCommandResult {
            id,
            command: "provider_tasks".into(),
            data: tasks.clone(),
            message: String::new(),
        };
        assert!(!app.handle_task_stop_event(&reply(11)));
        assert!(app.task_stop.native_tasks.is_empty());
        assert!(app.handle_task_stop_event(&reply(12)));
        assert_eq!(app.task_stop.native_tasks.len(), 1);
        app.reset_tasks_connection();
        assert!(app.task_stop.native_tasks.is_empty());
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(77));
    }

    #[test]
    fn remote_refresh_uses_the_wire_before_opening_tasks_and_rejects_old_session_reply() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_remote = true;
        app.remote_session_id = Some("parent".into());
        app.is_processing = true;
        app.current_message_id = Some(77);
        app.upsert_running_background_task("native".into(), "subagent: Review".into(), None);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let mut remote = backend::RemoteConnection::dummy();
            remote.set_session_id("parent".into());
            let (read, mut write) = remote.take_dummy_peer().unwrap().into_split();
            let mut read = tokio::io::BufReader::new(read);
            refresh_provider_tasks(&mut app, &mut remote).await;
            let mut line = String::new();
            tokio::time::timeout(std::time::Duration::from_secs(2),read.read_line(&mut line)).await.unwrap().unwrap();
            let request:crate::protocol::Request = serde_json::from_str(&line).unwrap();
            let crate::protocol::Request::RuntimeCommand {id, command,args} = request else {panic!("task request")};
            assert_eq!(command,"provider_tasks");
            assert!(args.is_empty());
            let reply = ServerEvent::RuntimeCommandResult {id,command,data:serde_json::json!([
                {"task_id":"native","run_id":"01","description":"Review","kind":"local_agent","status":"running","output":"Fresh findings"}]),message:String::new()};
            write.write_all(format!("{}\n",serde_json::to_string(&reply).unwrap()).as_bytes()).await.unwrap();
            let backend::RemoteRead::Event(event)=remote.next_event().await else {panic!("task reply")};
            app.handle_server_event(event, &mut remote);
            assert_eq!(app.task_stop.native_tasks[0].output,"Fresh findings");
            assert!(app.dialog.is_none());
            app.open_tasks_dialog();
            app.dialog = None;
            app.task_stop.native_refresh = None;
            refresh_provider_tasks(&mut app, &mut remote).await;
            assert!(app.task_stop.native_pending.is_some());
            app.tasks_session_changed("another-session");
            assert!(app.task_stop.native_tasks.is_empty());
            assert!(app.task_stop.native_pending.is_none());
            assert!(app.task_stop.local_native.is_none());
            assert!(!app.handle_task_stop_event(&reply));
            assert!(app.task_stop.native_tasks.is_empty());
            assert!(app.is_processing);
            assert_eq!(app.current_message_id,Some(77));
        });
    }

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
