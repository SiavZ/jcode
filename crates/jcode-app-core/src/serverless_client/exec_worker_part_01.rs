// Purpose: Exercise session forks, workspace changes, handshake failures and reconnects.
// Invariants: Reject stale attachments and cancel stalled startup without resubmitting a turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker/drain_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;
use crate::provider::Provider;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn execution_machine_cannot_cross_handoff_or_attachment_boundaries() {
    use super::super::Progress;
    let execution = ExecutionWorker::new(PathBuf::new());
    let attach = || {
        execution.state.lock().unwrap().worker = Some(Worker {
            task: AbortOnDropHandle::new(tokio::spawn(std::future::pending())),
            retire: CancellationToken::new(),
            images: Default::default(),
            machine: None,
        });
    };
    let frame = |seq, machine: &str| {
        Progress::Snapshot(jcode_serverless::gateway::LiveTurnProgress {
            seq,
            execution_machine: Some(machine.into()),
            ..Default::default()
        })
    };
    attach();
    let generation = execution.generation();
    execution.observe_execution(generation, &frame(4, "desk"));
    execution.observe_execution(generation, &frame(3, "stale"));
    assert_eq!(execution.machine().as_deref(), Some("desk"));
    execution.observe_execution(generation, &Progress::Handoff);
    assert!(execution.machine().is_none());
    execution.observe_execution(generation, &frame(1, "jcode-cloud"));
    assert_eq!(execution.machine().as_deref(), Some("jcode-cloud"));
    execution.set_session_id("another-session");
    attach();
    execution.observe_execution(generation, &frame(5, "stale"));
    execution.observe_execution(
        execution.generation(),
        &Progress::Snapshot(Default::default()),
    );
    assert!(execution.machine().is_none());
}

async fn worker_write_frame(stream: &mut BufReader<TcpStream>, frame: serde_json::Value) {
    stream
        .get_mut()
        .write_all(format!("{frame}\n").as_bytes())
        .await
        .unwrap();
}

async fn headers(stream: &mut BufReader<TcpStream>) -> String {
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
        headers.push_str(&line);
        if line == "\r\n" {
            return headers;
        }
    }
}

#[tokio::test]
async fn standalone_retrying_worker_does_not_offer_idle_close() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let task = tokio::spawn(async move {
        crate::tool::remote_exec::connect_worker_to_gateway(&addr, "session", "grant", None).await
    });
    let (socket, _) = listener.accept().await.unwrap();
    let mut socket = BufReader::new(socket);
    let request = headers(&mut socket).await;
    assert!(request.contains(jcode_serverless::gateway::CAP_EXEC_WORKER_V1));
    assert!(!request.contains(jcode_serverless::gateway::CAP_IDLE_CLOSE_V1));
    drop(socket);
    assert!(task.await.unwrap().is_err());
}

#[tokio::test]
async fn renewed_grant_reconnects_even_while_old_worker_is_live() {
    assert_reattaches(["old-grant", "renewed-grant"], false).await;
}

#[tokio::test]
async fn new_turn_reattaches_to_current_gateway_even_with_same_grant() {
    assert_reattaches(["same-grant", "same-grant"], true).await;
}

async fn assert_reattaches(grants: [&'static str; 2], fresh_turn: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    let server = tokio::spawn(async move {
        let mut previous: Option<BufReader<TcpStream>> = None;
        for grant in grants {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = BufReader::new(socket);
            let request = headers(&mut socket).await;
            assert!(request.contains(&format!(
                "{}: {grant}",
                jcode_serverless::auth_proxy::GRANT_HEADER
            )));
            socket.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
            if let Some(mut previous) = previous.take() {
                let mut line = String::new();
                assert_eq!(previous.read_line(&mut line).await.unwrap(), 0);
            }
            previous = Some(socket);
        }
        let mut line = String::new();
        assert_eq!(previous.unwrap().read_line(&mut line).await.unwrap(), 0);
    });
    let sid = execution.ensure_ready(&gateway, grants[0]).await.unwrap();
    let generation = execution.generation();
    // Recovery must reuse the live socket. The server accepts exactly
    // two connections, with the second reserved for normal rotation.
    execution
        .reconnect_pending(&gateway, grants[0], &sid, generation)
        .await
        .unwrap();
    for (url, grant, session, epoch) in [
        (gateway.as_str(), grants[0], "other", generation),
        (&gateway, grants[0], &sid, generation + 1),
        (&gateway, "different-grant", &sid, generation),
        ("other-gateway", grants[0], &sid, generation),
    ] {
        let error = execution
            .reconnect_pending(url, grant, session, epoch)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("no longer attached"));
    }
    if fresh_turn {
        execution
            .ensure_ready_for_turn(&gateway, grants[1])
            .await
            .unwrap();
    } else {
        execution.ensure_ready(&gateway, grants[1]).await.unwrap();
    }
    drop(execution);
    tokio::time::timeout(std::time::Duration::from_secs(180), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn workspace_aba_change_rejects_inflight_attachment() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let original = std::env::current_dir().unwrap();
    let execution = ExecutionWorker::new(original.clone());
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut socket = BufReader::new(socket);
        headers(&mut socket).await;
        accepted_tx.send(()).unwrap();
        release_rx.await.unwrap();
        socket.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
        let mut line = String::new();
        assert_eq!(socket.read_line(&mut line).await.unwrap(), 0);
    });
    let attach = tokio::spawn({
        let execution = execution.clone();
        async move { execution.ensure_ready(&gateway, "grant").await }
    });
    accepted_rx.await.unwrap();
    execution.set_working_dir(&original.join("other"));
    execution.set_working_dir(&original);
    release_tx.send(()).unwrap();
    assert!(
        attach
            .await
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("changed during")
    );
    assert!(execution.state.lock().unwrap().worker.is_none());
    tokio::time::timeout(std::time::Duration::from_secs(180), server)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn forks_use_independent_uuid_sessions() {
    let original = ExecutionWorker::new(PathBuf::from("/tmp"));
    original.set_session_id("actual_application_session");
    let a = original.fork();
    let b = original.fork();
    let a = a.state.lock().unwrap();
    let b = b.state.lock().unwrap();
    assert_ne!(a.session_id, b.session_id);
    assert_ne!(a.session_id, "actual_application_session");
    uuid::Uuid::parse_str(a.session_id.strip_prefix("sess_").unwrap()).unwrap();
    assert_eq!(a.working_dir, PathBuf::from("/tmp"));
}

#[tokio::test]
async fn reverse_worker_ready_bound_reconnect_and_drop() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let workspace = tempfile::tempdir().unwrap();
    let execution = ExecutionWorker::new(workspace.path().to_path_buf());
    execution.set_session_id("actual_mobile_session");
    let expected_dir = workspace.path().to_path_buf();
    let mut bus_events = crate::bus::Bus::global().subscribe();
    let (close_tx, close_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        for attempt in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let request = headers(&mut stream).await;
            assert!(request.starts_with("POST /v1/sessions/actual_mobile_session/worker HTTP/1.1"));
            assert!(request.contains(&format!(
                "{}: {}",
                jcode_serverless::gateway::WORKDIR_HEADER,
                expected_dir.display()
            )));
            assert!(request.contains(jcode_serverless::gateway::CAP_IDLE_CLOSE_V1));
            // Coalescing a frame with upgrade headers must not lose it.
            stream.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n{\"type\":\"probe_env\",\"id\":42,\"working_dir\":\"/wrong-directory\"}\n").await.unwrap();
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(frame["type"], "env_info");
            assert_eq!(
                frame["info"]["working_dir"],
                expected_dir.to_string_lossy().as_ref()
            );
            let call = serde_json::json!({
                "type": "call", "id": 43, "name": "write",
                "input": {"file_path": "worker-scope.txt", "content": "bound workspace"},
                "session_id": "spoofed_session", "message_id": "m", "tool_call_id": "tc",
                "working_dir": "/wrong-directory"
            });
            worker_write_frame(&mut stream, call).await;
            line.clear();
            stream.read_line(&mut line).await.unwrap();
            let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert_eq!(frame["type"], "result");
            assert!(frame["error"].is_null(), "{frame}");
            assert_eq!(
                std::fs::read_to_string(expected_dir.join("worker-scope.txt")).unwrap(),
                "bound workspace"
            );
            let mut saw_bound_session = false;
            while let Ok(event) = bus_events.try_recv() {
                if let crate::bus::BusEvent::FileTouch(touch) = event
                    && touch.path == expected_dir.join("worker-scope.txt")
                {
                    assert_eq!(touch.session_id, "actual_mobile_session");
                    saw_bound_session = true;
                }
            }
            assert!(
                saw_bound_session,
                "worker must publish actual bound session, not frame session"
            );
            if attempt == 1 {
                let _ = close_tx.send(());
                let mut line = String::new();
                assert_eq!(
                    stream.read_line(&mut line).await.unwrap(),
                    0,
                    "dropping provider must close worker"
                );
                return;
            }
        }
    });
    assert_eq!(
        execution.ensure_ready(&gateway, "grant").await.unwrap(),
        "actual_mobile_session"
    );
    // Wait on task completion, not an arbitrary reconnect delay.
    let worker = execution.state.lock().unwrap().worker.take().unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(180), async {
        while !worker.task.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    execution.state.lock().unwrap().worker = Some(worker);
    execution.ensure_ready(&gateway, "grant").await.unwrap();
    close_rx.await.unwrap();
    drop(execution);
    tokio::time::timeout(std::time::Duration::from_secs(180), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn rejected_attachment_fails_closed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        headers(&mut stream).await;
        stream
            .get_mut()
            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .await
            .unwrap();
        // A failed attach must never submit a turn or silently run a local model.
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    });
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    let error = execution.ensure_ready(&gateway, "grant").await.unwrap_err();
    assert!(format!("{error:#}").contains("403 Forbidden"));
    assert!(execution.state.lock().unwrap().worker.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn provider_reattaches_after_preflight_disconnect_before_only_turn() {
    use futures::StreamExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
    let check = Arc::clone(&execution);
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut worker = BufReader::new(stream);
        assert!(
            headers(&mut worker)
                .await
                .starts_with("POST /v1/sessions/mobile_session/worker ")
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept())
                .await
                .is_err(),
            "turn submitted before worker upgrade"
        );
        worker.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let mut health = BufReader::new(stream);
        assert!(headers(&mut health).await.starts_with("GET /health "));
        // Hold the preflight response until the initial worker has exited.
        drop(worker);
        tokio::time::timeout(std::time::Duration::from_secs(180), async {
            while !check
                .state
                .lock()
                .unwrap()
                .worker
                .as_ref()
                .unwrap()
                .task
                .is_finished()
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        drop(check);
        let body = r#"{"capabilities":["turn_context.v1","turns.cancel.v1"]}"#;
        health.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let mut worker = BufReader::new(stream);
        assert!(
            headers(&mut worker)
                .await
                .starts_with("POST /v1/sessions/mobile_session/worker ")
        );
        worker.get_mut().write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: jcode-exec-worker\r\nConnection: Upgrade\r\n\r\n").await.unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let mut turn = BufReader::new(stream);
        assert!(
            headers(&mut turn)
                .await
                .starts_with("POST /v1/sessions/mobile_session/turn ")
        );
        let body = r#"{"response":"remote agent response"}"#;
        turn.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        let mut line = String::new();
        assert_eq!(worker.read_line(&mut line).await.unwrap(), 0);
    });
    let provider = super::super::ServerlessGatewayProvider {
        inference: None,
        gateway_url: gateway,
        grant: "grant".to_string(),
        grant_lifecycle: None,
        selection: std::sync::Mutex::new(super::super::exact_route::Selection::new(
            "anthropic".into(),
        )),
        serving: Default::default(),
        interrupts: Default::default(),
        execution,
    };
    provider.set_session_id("mobile_session");
    assert!(provider.owns_agent_loop());
    let mut events = provider
        .complete(
            &[crate::message::Message::user("hello")],
            &[],
            "",
            Some("upstream_resume_not_session"),
        )
        .await
        .unwrap();
    assert!(
        matches!(events.next().await.unwrap().unwrap(), crate::message::StreamEvent::TextDelta(text) if text == "remote agent response")
    );
    drop(events);
    drop(provider);
    tokio::time::timeout(std::time::Duration::from_secs(180), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn stalled_upgrade_has_bounded_startup_and_cancels_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let attempt = tokio::spawn(async move {
        let execution = ExecutionWorker::new(std::env::current_dir().unwrap());
        execution.ensure_ready(&gateway, "grant").await
    });
    let (stream, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(stream);
    headers(&mut stream).await;
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(180), attempt)
            .await
            .expect("worker startup must be bounded")
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    let mut line = String::new();
    assert_eq!(stream.read_line(&mut line).await.unwrap(), 0);
}

#[path = "exec_worker/drain_tests.rs"]
mod drain;
