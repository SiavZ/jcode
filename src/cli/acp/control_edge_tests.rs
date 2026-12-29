//! Purpose: Verify ACP control frame recovery and close semantics.
//! Invariants: Fixtures use private daemon streams with no external effects.
//! Outbound module/file tree:
//! src/cli/acp/control_edge_tests.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tokio [test]
//! ├── src/cli/acp.rs
//! └── src/cli/acp/control.rs
use super::*;
use std::time::Duration;

#[tokio::test]
async fn auth_never_again_actual_cancel_unroutes_before_reply_and_next_turn() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
    let (output, capture) = tokio::io::duplex(4096);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    let (reader, mut writer) = daemon.into_split();
    let mut requests = BufReader::new(reader).lines();
    let mut capture = BufReader::new(capture).lines();
    let prompt = |id| JsonRpcMessage {
        id: Some(json!(id)),
        method: Some("session/prompt".into()),
        params: json!({"sessionId":"fixture", "prompt":[{"type":"text", "text":"fixture"}]}),
    };
    runtime.handle_session_prompt(prompt(7)).await.unwrap();
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::SetToolApproval { enabled: true, .. }
    ));
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    let Request::Message { id, .. } = request else {
        panic!("expected prompt")
    };
    runtime
        .handle_session_cancel(JsonRpcMessage {
            id: None,
            method: Some("session/cancel".into()),
            params: json!({"sessionId":"fixture"}),
        })
        .await
        .unwrap();
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(request, Request::Cancel { .. }));
    let blocked = session.writer.lock().await;
    assert!(
        session
            .send(&Request::SetToolApproval {
                id: 90,
                full_access: false,
                checks_access: false,
                enabled: true
            })
            .await
            .is_err(),
        "cancellation must still prohibit enabling approvals"
    );
    writer
        .write_all(
            format!(
                "{}\n",
                json!({"type":"error", "id":id, "message":"interrupted"})
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(25), capture.next_line())
            .await
            .is_err(),
        "a cancelled prompt must finish permission cleanup before replying"
    );
    assert!(session.cancel_requested.load(Ordering::SeqCst));
    assert!(session.prompt_running.load(Ordering::SeqCst));
    drop(blocked);
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::SetToolApproval { enabled: false, .. }
    ));
    let reply: Value = serde_json::from_str(&capture.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(reply["result"]["stopReason"], "cancelled");
    assert!(!session.cancel_requested.load(Ordering::SeqCst));
    assert!(!session.prompt_running.load(Ordering::SeqCst));

    runtime
        .handle_message(JsonRpcMessage {
            id: Some(json!(8)),
            method: Some("session/set_config_option".into()),
            params: json!({"sessionId":"fixture", "configId":"reasoning_effort", "value":"high"}),
        })
        .await
        .unwrap();
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    let Request::SetReasoningEffort { id, .. } = request else {
        panic!("expected effort")
    };
    writer
        .write_all(
            format!(
                "{}\n",
                json!({"type":"reasoning_effort_changed", "id":id,
        "effort":"high", "model":"claude-opus-5-5", "error":null})
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&capture.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(reply["id"], 8);
    assert!(reply.get("error").is_none(), "{reply}");

    runtime.handle_session_prompt(prompt(9)).await.unwrap();
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::SetToolApproval { enabled: true, .. }
    ));
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    let Request::Message { id, .. } = request else {
        panic!("expected next prompt")
    };
    writer
        .write_all(format!("{}\n", json!({"type":"done", "id":id})).as_bytes())
        .await
        .unwrap();
    let request: Request =
        serde_json::from_str(&requests.next_line().await.unwrap().unwrap()).unwrap();
    assert!(matches!(
        request,
        Request::SetToolApproval { enabled: false, .. }
    ));
    loop {
        let reply: Value =
            serde_json::from_str(&capture.next_line().await.unwrap().unwrap()).unwrap();
        if reply["id"] == 9 {
            assert_eq!(reply["result"]["stopReason"], "end_turn");
            break;
        }
    }
    assert!(!session.prompt_running.load(Ordering::SeqCst));
}

#[tokio::test]
async fn timeout_keeps_partial_daemon_frame_for_next_reader() {
    let (client, peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let mut session = DaemonSession::new("fixture".into(), reader, writer, 1);
    session.control_timeout = Duration::from_millis(30);
    let (_, mut writer) = peer.into_split();
    writer
        .write_all(b"{\"type\":\"text_delta\",\"text\":\"half")
        .await
        .unwrap();
    assert!(
        wait_for_effort_changed(&session, 1)
            .await
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    writer.write_all(b" frame\"}\n").await.unwrap();
    assert!(
        matches!(session.read_event().await.unwrap(), ServerEvent::TextDelta { text } if text == "half frame")
    );
}

#[tokio::test]
async fn model_acknowledgement_preserves_mutation_when_cancel_arrives_after_reply() {
    let (client, peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("fixture".into(), reader, writer, 1);
    let (_, mut writer) = peer.into_split();
    let event = json!({"type":"model_changed","id":1,"model":"applied-model","provider_name":"openai","error":null});
    writer
        .write_all(format!("{event}\n").as_bytes())
        .await
        .unwrap();
    wait_for_model_changed(&session, 1).await.unwrap();
    session.cancel_requested.store(true, Ordering::SeqCst);
    session.cancel_notify.notify_waiters();
    assert_eq!(
        session.ui_state.lock().await.model.as_deref(),
        Some("applied-model")
    );
}

#[tokio::test]
async fn session_close_wakes_catalog_prompt_and_releases_reader() {
    let (client, peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("fixture".into(), reader, writer, 1));
    session.prompt_running.store(true, Ordering::SeqCst);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    runtime.stdout = Arc::new(Mutex::new(Box::new(tokio::io::sink())));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    let owner = runtime.clone();
    let prompt = session.clone();
    let task = tokio::spawn(async move {
        owner
            .run_prompt(json!(1), prompt, "/models".into(), vec![], None)
            .await
    });
    let (reader, mut writer) = peer.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    runtime
        .handle_session_close(JsonRpcMessage {
            id: Some(json!(2)),
            method: Some("session/close".into()),
            params: json!({"sessionId":"fixture"}),
        })
        .await
        .unwrap();
    line.clear();
    reader.read_line(&mut line).await.unwrap();
    let cancel: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(cancel["type"], "cancel");
    let reply = json!({"type":"session_retired","id":cancel["id"]});
    writer
        .write_all(format!("{reply}\n").as_bytes())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!session.prompt_running.load(Ordering::SeqCst));
    session_close::wait_removed(&runtime).await;
    assert!(session.reader.try_lock().is_ok());
}

/// What a daemon stop leaves for a session whose prompt it cut.
fn cut_prompt(id: &str) -> Value {
    json!({"reload_id":"shutdown-1","session_id":id,"role":"interrupted_peer",
        "status":"pending","reason":"attached turn running at daemon shutdown",
        "directive":{"reconnect_notice":null,"continuation_message":"continue"},
        "created_at":chrono::Utc::now().to_rfc3339()})
}

/// The bridge restarted since the session's turn parked, so it is not loaded.
/// The daemon knows who else is attached; with no daemon the wait has no owner.
#[cfg(unix)]
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn closing_an_unloaded_session_ends_its_kept_wait() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let socket = home.path().join("daemon.sock");
    let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", &socket);
    let waits = home.path().join("provider-waits");
    std::fs::create_dir(&waits).unwrap();
    let record = |id: &str| {
        let name: String = id.bytes().map(|b| format!("{b:02x}")).collect();
        waits.join(format!("{name}.json"))
    };
    for id in ["closed", "other"] {
        let state = json!({"session_id":id,"generation":"g","resume_at":"2026-12-24T18:00:00Z",
            "quota_resumes_used":0,"overload_resumes_used":0,"kind":"UsageLimit",
            "system_reminder":null});
        std::fs::write(record(id), state.to_string()).unwrap();
    }
    // A daemon stop cut both sessions' prompts and nothing continued them yet.
    let owed = home.path().join("reload-recovery");
    std::fs::create_dir(&owed).unwrap();
    for id in ["closed", "other"] {
        std::fs::write(owed.join(format!("{id}.json")), cut_prompt(id).to_string()).unwrap();
    }
    let still_owed = |id: &str| {
        let intent = std::fs::read(owed.join(format!("{id}.json"))).unwrap();
        serde_json::from_slice::<Value>(&intent).unwrap()["status"] == "pending"
    };
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    runtime.stdout = Arc::new(Mutex::new(Box::new(tokio::io::sink())));
    let close = |id: &str| {
        runtime.handle_session_close(JsonRpcMessage {
            id: Some(json!(2)),
            method: Some("session/close".into()),
            params: json!({"sessionId":id}),
        })
    };
    let daemon = async |listener: tokio::net::UnixListener, reply: Value| {
        let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .expect("the daemon was not asked")
            .unwrap();
        let (read, mut write) = stream.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        let reply = format!("{reply}\n");
        write.write_all(reply.as_bytes()).await.unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let done = daemon(listener, json!({"type":"done","id":1}));
    let (closed, request) = tokio::join!(close("closed"), done);
    closed.unwrap();
    assert_eq!(request, json!({"type":"cancel","id":1,"close":"closed"}));
    assert!(record("closed").exists(), "the daemon decides");
    assert!(still_owed("closed"), "the daemon decides");
    close("closed").await.unwrap();
    assert!(
        !still_owed("closed"),
        "the closed session's prompt is run again"
    );
    assert!(still_owed("other"));
    assert!(!record("closed").exists(), "a later attach would resume it");
    assert!(record("other").exists());
    // A daemon that runs and refuses the close still owes the continuation.
    std::fs::remove_file(&socket).unwrap();
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let refused = daemon(listener, json!({"type":"error","id":1,"message":"no"}));
    tokio::join!(close("other"), refused).0.unwrap();
    assert!(still_owed("other"), "the refused close ended it");
}

/// A prompt's message and a large daemon reply (the model catalog) once
/// blocked each other: the daemon reads no request while it writes, and a
/// starting prompt stops the idle reader. `send` must read until it lands.
#[tokio::test]
async fn send_drains_daemon_events_while_its_write_is_blocked() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("fixture".into(), reader, writer, 1);
    const EVENTS: u64 = 20_000;
    let (daemon_reader, mut daemon_writer) = daemon.into_split();
    let daemon = tokio::spawn(async move {
        // Write far past both socket buffers before reading anything.
        for id in 0..EVENTS {
            let line = format!(
                "{}\n",
                serde_json::to_string(&ServerEvent::Ack { id }).unwrap()
            );
            daemon_writer.write_all(line.as_bytes()).await.unwrap();
        }
        let mut line = String::new();
        BufReader::new(daemon_reader)
            .read_line(&mut line)
            .await
            .unwrap();
        serde_json::from_str::<Request>(&line).unwrap()
    });
    let content = "x".repeat(256 * 1024);
    let request = Request::Message {
        id: 9,
        jarvis_voice: false,
        content: content.clone(),
        images: Vec::new(),
        system_reminder: None,
        active_skill: None,
        no_reply: false,
        typed: None,
    };
    tokio::time::timeout(Duration::from_secs(10), session.send(&request))
        .await
        .expect("send deadlocked against a blocked daemon write")
        .unwrap();
    let Request::Message { content: got, .. } = daemon.await.unwrap() else {
        panic!("daemon should receive the message");
    };
    assert_eq!(got, content);
    // Every drained event is still delivered, in wire order.
    for expected in 0..EVENTS {
        let ServerEvent::Ack { id } = session.read_event().await.unwrap() else {
            panic!("expected ack {expected}");
        };
        assert_eq!(id, expected);
    }
}

/// A session whose wire to the daemon is busy, a runtime that has it, the
/// daemon's requests and the client's replies.
async fn busy_session() -> (
    Arc<DaemonSession>,
    AcpRuntime,
    tokio::io::Lines<BufReader<crate::transport::ReadHalf>>,
    tokio::io::Lines<BufReader<tokio::io::DuplexStream>>,
) {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let mut session = DaemonSession::new("fixture".into(), reader, writer, 1);
    session.control_timeout = Duration::from_millis(50);
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
    let (output, replies) = tokio::io::duplex(4096);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let mut sessions = runtime.sessions.lock().await;
    sessions.insert("fixture".into(), session.clone());
    drop(sessions);
    let (reader, writer) = daemon.into_split();
    std::mem::forget(writer);
    (
        session,
        runtime,
        BufReader::new(reader).lines(),
        BufReader::new(replies).lines(),
    )
}

async fn next<R: tokio::io::AsyncBufRead + Unpin>(lines: &mut tokio::io::Lines<R>) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(3), lines.next_line())
        .await
        .expect("no line within 3 s");
    serde_json::from_str(&line.unwrap().unwrap()).unwrap()
}

fn close() -> JsonRpcMessage {
    JsonRpcMessage {
        id: Some(json!(2)),
        method: Some("session/close".into()),
        params: json!({"sessionId":"fixture"}),
    }
}

#[tokio::test]
async fn a_close_on_a_busy_wire_still_stops_the_turn_or_says_it_did_not() {
    let (session, runtime, mut requests, mut replies) = busy_session().await;
    let busy = session.writer.lock().await;
    runtime.handle_session_close(close()).await.unwrap();
    drop(busy);
    assert_eq!(next(&mut requests).await["type"], "cancel");
    // Delivery without a receipt cannot establish retirement.
    assert!(next(&mut replies).await["error"].is_object());
    assert!(runtime.sessions.lock().await.contains_key("fixture"));

    let (session, runtime, _requests, mut replies) = busy_session().await;
    let _busy = session.writer.lock().await;
    runtime.handle_session_close(close()).await.unwrap();
    assert!(next(&mut replies).await["error"].is_object());
    assert!(runtime.sessions.lock().await.contains_key("fixture"));
}

#[cfg(unix)]
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn a_close_after_the_daemon_stopped_ends_the_cut_prompt() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", home.path().join("daemon.sock"));
    let owed = home.path().join("reload-recovery");
    std::fs::create_dir(&owed).unwrap();
    let owed = owed.join("fixture.json");
    std::fs::write(&owed, cut_prompt("fixture").to_string()).unwrap();
    let (session, runtime, requests, mut replies) = busy_session().await;
    drop(requests);
    session.writer.lock().await.shutdown().await.unwrap();
    runtime.handle_session_close(close()).await.unwrap();
    assert_eq!(next(&mut replies).await["result"], json!({}));
    assert!(runtime.sessions.lock().await.is_empty());
    let left: Value = serde_json::from_slice(&std::fs::read(&owed).unwrap()).unwrap();
    assert_eq!(left["status"], "delivered", "run again later: {left}");
}

/// F-B9-3: the tool waited for this answer until Stop, with no card left.
#[tokio::test]
async fn an_approval_answer_on_a_busy_wire_still_arrives() {
    let (session, runtime, mut requests, _replies) = busy_session().await;
    let answer = Request::ToolApprovalResponse {
        id: 5,
        request_id: "r".into(),
        allow: true,
        defer: false,
    };
    let busy = session.writer.lock().await;
    let sent = {
        let session = session.clone();
        tokio::spawn(async move { runtime.answer_daemon(&session, answer).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(busy);
    assert_eq!(next(&mut requests).await["type"], "tool_approval_response");
    sent.await.unwrap();
}
