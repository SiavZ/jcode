// Purpose: Drive callback traffic across retiring and replacement worker sockets.
// Invariants: Keep accepted replies and cancellations on their original connection and bound drain time.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/exec_worker/drain_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-message-types/src/cache.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, NativeToolResult, NativeToolResultSender};
async fn turn_socket(
    execution: &ExecutionWorker,
    listener: &TcpListener,
    grant: &str,
) -> BufReader<TcpStream> {
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let upgrade = async {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        headers(&mut stream).await;
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
            .await
            .unwrap();
        stream
    };
    let (ready, socket) = tokio::join!(
        execution.ensure_ready_for_turn(&gateway, grant),
        timeout(Duration::from_secs(180), upgrade),
    );
    ready.unwrap();
    socket.expect("each turn needs a new worker socket")
}

async fn reply(peer: &mut BufReader<TcpStream>) -> Option<serde_json::Value> {
    let mut line = String::new();
    let n = timeout(Duration::from_secs(180), peer.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    (n > 0).then(|| serde_json::from_str(&line).unwrap())
}

// A callback is an observable acceptance barrier and stays pending until
// its receipt or cancellation. No shell, timing delays or live provider.
#[derive(Clone)]
struct Callback(NativeToolResultSender);

#[async_trait::async_trait]
impl Provider for Callback {
    fn name(&self) -> &str {
        "drain-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.0.clone())
    }
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        use jcode_message_types::cache::{CacheObservation, WireInput};
        Ok(Box::pin(futures::stream::iter([
            Ok(StreamEvent::MeteredCost(Some(50))),
            Ok(StreamEvent::CacheObservation(CacheObservation::Input(
                WireInput {
                    system: Some(1),
                    tools: Some(2),
                    items: vec![3],
                },
            ))),
            Ok(StreamEvent::NativeToolCall {
                request_id: "pending".into(),
                tool_name: "read".into(),
                input: serde_json::json!({}),
            }),
        ])))
    }
}

async fn pending_callback(
    execution: &ExecutionWorker,
    peer: &mut BufReader<TcpStream>,
    id: u64,
) -> tokio::sync::mpsc::Receiver<NativeToolResult> {
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    let provider: Arc<dyn Provider> = Arc::new(Callback(tx));
    let session = execution.state.lock().unwrap().session_id.clone();
    let (models, _) = tokio::sync::watch::channel(Default::default());
    let binding = super::super::super::inference::Binding::new(&session, &provider, models);
    worker_write_frame(
        peer,
        serde_json::json!({
            "type": "infer", "id": id, "binding": binding.0, "messages": [], "tools": [],
            "system": "", "callback_v1": {"owns_loop": false, "handles_tools": true}
        }),
    )
    .await;
    // The provider's input hashes must not precede the callback on the wire.
    let frame = reply(peer).await.unwrap();
    assert_eq!(frame["type"], "infer_callback", "{frame}");
    assert_eq!(frame["id"], id);
    rx
}

#[tokio::test]
async fn rotation_drains_only_accepted_rpcs_and_keeps_cancels_on_the_old_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let execution = ExecutionWorker::new(dir.path().into());
    let mut old = turn_socket(&execution, &listener, "grant").await;
    let mut first = pending_callback(&execution, &mut old, 1).await;
    let cancelled = pending_callback(&execution, &mut old, 2).await;
    let mut new = turn_socket(&execution, &listener, "grant").await;
    // The same IDs can be active on both sockets. No late work is allowed
    // on the old connection, even with a previously unused ID.
    let mut current = pending_callback(&execution, &mut new, 2).await;
    worker_write_frame(
        &mut old,
        serde_json::json!({
            "type": "call", "id": 3, "name": "write", "session_id": "s",
            "message_id": "m", "tool_call_id": "t",
            "input": {"file_path": "late", "content": "must not run"}
        }),
    )
    .await;
    worker_write_frame(&mut old, serde_json::json!({"type":"cancel","id":2})).await;
    let receipt = |id, content| {
        serde_json::json!({
            "type": "infer_receipt", "id": id, "request_id": "pending", "content": content, "is_error": false
        })
    };
    worker_write_frame(&mut old, receipt(1, "original")).await;
    let end = reply(&mut old).await.unwrap();
    assert_eq!(end["type"], "infer_end", "{end}");
    assert_eq!(end["id"], 1);
    assert!(end["error"].is_null());
    assert!(reply(&mut old).await.is_none());
    assert_eq!(
        first.try_recv().unwrap().result.output.as_deref(),
        Some("original")
    );
    assert!(cancelled.is_closed() && cancelled.is_empty());
    assert!(!dir.path().join("late").exists());
    worker_write_frame(&mut new, receipt(2, "current")).await;
    assert_eq!(reply(&mut new).await.unwrap()["type"], "infer_end");
    assert_eq!(
        current.try_recv().unwrap().result.output.as_deref(),
        Some("current")
    );
}

#[tokio::test]
async fn binding_change_or_drop_aborts_active_and_draining_sockets() {
    for change in ["session", "workspace", "grant", "endpoint", "owner"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let execution = ExecutionWorker::new(dir.path().into());
        let mut old = turn_socket(&execution, &listener, "grant").await;
        let mut prior = pending_callback(&execution, &mut old, 1).await;
        let mut active = turn_socket(&execution, &listener, "grant").await;
        let mut current = pending_callback(&execution, &mut active, 1).await;
        assert!(!prior.is_closed());
        match change {
            "session" => assert!(execution.set_session_id("different")),
            "workspace" => execution.set_working_dir(&dir.path().join("different")),
            "grant" => drop(turn_socket(&execution, &listener, "renewed").await),
            "endpoint" => {
                let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
                drop(turn_socket(&execution, &other, "grant").await);
            }
            "owner" => drop(execution),
            _ => unreachable!(),
        }
        assert!(reply(&mut old).await.is_none(), "{change}");
        assert!(reply(&mut active).await.is_none(), "{change}");
        for channel in [&mut prior, &mut current] {
            assert!(
                timeout(Duration::from_secs(180), channel.recv())
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }
}

#[tokio::test]
async fn drain_timeout_bounds_a_stalled_callback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    let mut old = turn_socket(&execution, &listener, "grant").await;
    let mut prior = pending_callback(&execution, &mut old, 1).await;
    let _active = turn_socket(&execution, &listener, "grant").await;
    let mut task = execution.state.lock().unwrap().draining.pop().unwrap();
    tokio::time::pause();
    assert!(timeout(Duration::from_secs(600), &mut task).await.is_err());
    let error = timeout(Duration::from_secs(31), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    tokio::time::resume();
    assert!(error.to_string().contains("drain timed out"));
    assert!(reply(&mut old).await.is_none());
    assert!(
        timeout(Duration::from_secs(180), prior.recv())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn saturated_drain_set_rejects_turn_without_evicting_any_worker() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    let _active = turn_socket(&execution, &listener, "grant").await;
    execution.state.lock().unwrap().draining = (0..MAX_DRAINING_WORKERS)
        .map(|_| AbortOnDropHandle::new(tokio::spawn(std::future::pending())))
        .collect();
    let error = execution
        .ensure_ready_for_turn(&gateway, "grant")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("before turn submission"));
    let state = execution.state.lock().unwrap();
    assert!(!state.worker.as_ref().unwrap().retire.is_cancelled());
    assert_eq!(state.draining.len(), MAX_DRAINING_WORKERS);
    assert!(state.draining.iter().all(|task| !task.is_finished()));
}

#[tokio::test]
async fn changing_workspace_aborts_previous_worker() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        headers(&mut stream).await;
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n")
            .await
            .unwrap();
        let mut line = String::new();
        assert_eq!(stream.read_line(&mut line).await.unwrap(), 0);
    });
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    execution.ensure_ready(&gateway, "grant").await.unwrap();
    execution.set_working_dir(Path::new("/new-workspace"));
    assert!(execution.state.lock().unwrap().worker.is_none());
    tokio::time::timeout(std::time::Duration::from_secs(180), server)
        .await
        .unwrap()
        .unwrap();
}
