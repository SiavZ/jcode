// Purpose: Exercise provider refresh and stop operations with a standalone provider and remote wire fixtures.
// Invariants: Ignore old session replies and keep the parent chat turn active while controls settle.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/replies.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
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
