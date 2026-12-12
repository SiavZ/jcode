// Purpose: Preserve the exec worker implementation in bounded source parts.

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};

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
            crate::tool::remote_exec::connect_worker_to_gateway(&addr, "session", "grant", None)
                .await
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
        execution.ensure_ready(&gateway, grants[0]).await.unwrap();
        if fresh_turn {
            execution
                .ensure_ready_for_turn(&gateway, grants[1])
                .await
                .unwrap();
        } else {
            execution.ensure_ready(&gateway, grants[1]).await.unwrap();
        }
        drop(execution);
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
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
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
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
                assert!(
                    request.starts_with("POST /v1/sessions/actual_mobile_session/worker HTTP/1.1")
                );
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
                    if let crate::bus::BusEvent::FileTouch(touch) = event {
                        if touch.path == expected_dir.join("worker-scope.txt") {
                            assert_eq!(touch.session_id, "actual_mobile_session");
                            saw_bound_session = true;
                        }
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
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !worker.0.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        execution.state.lock().unwrap().worker = Some(worker);
        execution.ensure_ready(&gateway, "grant").await.unwrap();
        close_rx.await.unwrap();
        drop(execution);
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
            .await
            .unwrap()
            .unwrap();
    }

    async fn worker_write_frame(stream: &mut BufReader<TcpStream>, frame: serde_json::Value) {
        stream
            .get_mut()
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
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
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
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
    async fn provider_attaches_before_turn_and_uses_application_session() {
        use crate::provider::Provider;
        use futures::StreamExt;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway = format!("http://{}", listener.local_addr().unwrap());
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
            let body = r#"{"capabilities":["turn_context.v1","turns.cancel.v1"]}"#;
            health.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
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
            served_account: Default::default(),
            interrupts: Default::default(),
            execution: ExecutionWorker::new(std::env::current_dir().unwrap()),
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
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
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
            tokio::time::timeout(std::time::Duration::from_secs(20), attempt)
                .await.expect("worker startup must be bounded")
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("timed out")
        );
        let mut line = String::new();
        assert_eq!(stream.read_line(&mut line).await.unwrap(), 0);
    }
}
