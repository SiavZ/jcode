//! Purpose: Keep ACP prompts alive through transient daemon trouble.
//! Invariants: Fixtures use private streams or a temporary socket and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/daemon_recovery_tests.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! └── src/cli/acp.rs
//! Inbound consuming file tree:
//! src/cli/acp/daemon_recovery_tests.rs
//! ├── src/cli/acp.rs
//! └── src/cli/acp/route_pin_tests.rs
use super::*;
use std::time::Duration;
const NOTHING_TO_RESUME: &str =
    "had no interrupted turn to resume. Check the conversation before you send the message again.";

#[tokio::test]
async fn prompt_survives_a_send_that_waits_past_the_deadline() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let mut session = DaemonSession::new("fixture".into(), reader, writer, 1);
    session.control_timeout = Duration::from_millis(50);
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(65536);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    session.prompt_running.store(true, Ordering::SeqCst);
    // Another request holds the wire past the deadline, as under heavy load.
    let busy = session.writer.lock().await;
    let prompt = session.clone();
    let task = tokio::spawn(async move {
        runtime
            .run_prompt(json!(1), prompt, "hello".into(), vec![], None)
            .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(busy);
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(2), read.read_line(&mut line))
        .await
        .expect("the prompt gave up instead of sending its message")
        .unwrap();
    let Request::Message { id, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("expected the prompt's message, got {line}");
    };
    write
        .write_all(format!("{}\n", json!({"type":"done","id":id})).as_bytes())
        .await
        .unwrap();
    task.await.unwrap().unwrap();
    let mut output = BufReader::new(capture);
    line.clear();
    output.read_line(&mut line).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["result"]["stopReason"],
        "end_turn"
    );
}

/// `JCODE_SOCKET` as it was before the test pointed it at a fixture socket.
pub(super) struct RestoreSocket(pub(super) Option<std::ffi::OsString>);
impl Drop for RestoreSocket {
    fn drop(&mut self) {
        match &self.0 {
            Some(socket) => crate::env::set_var("JCODE_SOCKET", socket),
            None => crate::env::remove_var("JCODE_SOCKET"),
        }
    }
}

async fn send_line(write: &mut tokio::net::unix::OwnedWriteHalf, event: Value) {
    write
        .write_all(format!("{event}\n").as_bytes())
        .await
        .unwrap();
}

fn turn_started() -> Value {
    json!({"type":"turn_started","identity":{"runtime_generation":"r1","turn_id":1}})
}

/// The next daemon on the same socket: answers the reattach handshake, then
/// runs the continuation turn, which it returns. The first `drop_first`
/// connections close right after the handshake.
async fn serve_next_daemon(
    listener: &tokio::net::UnixListener,
    drop_first: usize,
    interrupted: bool,
) -> Value {
    let mut dropped = 0;
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        loop {
            let mut line = String::new();
            if read.read_line(&mut line).await.unwrap() == 0 {
                break; // a connection that closed unasked, such as a probe
            }
            let request: Value = serde_json::from_str(&line).unwrap();
            let id = request["id"].clone();
            let reply = match request["type"].as_str().unwrap() {
                "subscribe" => {
                    send_line(
                        &mut write,
                        json!({"type":"history","id":1,"session_id":"fixture",
                        "messages":[{"role":"user","content":"hello"}],"was_interrupted":interrupted}),
                    )
                    .await;
                    json!({"type":"done","id":1})
                }
                "get_model_catalog" => {
                    json!({"type":"history","id":id,"session_id":"fixture","messages":[]})
                }
                "set_tool_approval" => json!({"type":"error","id":0,"message":"unsupported"}),
                "message" => {
                    send_line(&mut write, json!({"type":"text_delta","text":"continued"})).await;
                    send_line(&mut write, json!({"type":"done","id":id})).await;
                    // This arrives between prompts, on the replacement connection.
                    let finished = "**Background task** `bg1` · `subagent` · ✓ completed · 1.0s · exit 0\n\n_Full output:_ `bg action=\"output\" task_id=\"bg1\"`";
                    send_line(&mut write, json!({"type":"notification","from_session":"jcode",
                        "notification_type":{"kind":"message","scope":"background"},"message":finished})).await;
                    return request;
                }
                _ => json!({"type":"done","id":id}),
            };
            send_line(&mut write, reply).await;
            if request["type"] == "set_tool_approval" && dropped < drop_first {
                // The reattach is done; this daemon goes away before the
                // continuation is written (the test runtime is single-threaded).
                dropped += 1;
                break;
            }
        }
    }
}

/// `jcode server reload` mid-turn: the daemon ends the turn, drops the
/// connection and comes back on the same socket with the turn marked
/// interrupted. Not `interrupted`: the daemon was already reloading, answered
/// the message with a bare Reloading and died partway through a frame.
async fn prompt_across_a_reload(drop_first: usize, interrupted: bool) {
    let _env = crate::storage::lock_test_env();
    let _restore = RestoreSocket(jcode_env::var_os("JCODE_SOCKET"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reload.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    crate::env::set_var("JCODE_SOCKET", &path);
    let (reader, writer) = crate::server::connect_socket(&path)
        .await
        .unwrap()
        .into_split();
    let (old, _) = listener.accept().await.unwrap();
    let session = Arc::new(
        DaemonSession::new("fixture".into(), reader, writer, 1)
            .with_working_dir(dir.path().to_path_buf()),
    );
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(1 << 20);
    runtime
        .jcode_ext
        .set(vec!["steer".into(), "subagents".into()])
        .unwrap();
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    session.prompt_running.store(true, Ordering::SeqCst);
    let prompt = tokio::spawn({
        let runtime = runtime.clone();
        let session = session.clone();
        async move {
            runtime
                .run_prompt(json!(1), session, "hello".into(), vec![], None)
                .await
        }
    });

    let (read, mut write) = old.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    read.read_line(&mut line).await.unwrap();
    let Request::Message { id, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("expected the prompt's message, got {line}");
    };
    if interrupted {
        send_line(&mut write, json!({"type":"ack","id":id})).await;
        send_line(&mut write, turn_started()).await;
        send_line(&mut write, json!({"type":"text_delta","text":"started "})).await;
        for event in [
            json!({"type":"tool_start","id":"call1","name":"Agent"}),
            json!({"type":"tool_exec","id":"call1","name":"Agent"}),
            json!({"type":"tool_done","id":"call1","name":"Agent",
                "output":"Async agent launched successfully.\nagentId: bg1"}),
        ] {
            send_line(&mut write, event).await;
        }
        // A follow-up accepted just before shutdown never reached the model.
        runtime
            .handle_steer(JsonRpcMessage {
                id: Some(json!(2)),
                method: Some("_jcode/steer".into()),
                params: json!({"sessionId":"fixture","clientId":"pending",
                "prompt":[{"type":"text","text":"also this"}]}),
            })
            .await
            .unwrap();
        line.clear();
        read.read_line(&mut line).await.unwrap();
        assert!(matches!(
            serde_json::from_str(&line).unwrap(),
            Request::SoftInterrupt { .. }
        ));
        send_line(&mut write, json!({"type":"reloading"})).await;
        send_line(&mut write, json!({"type":"done","id":id})).await;
    } else {
        send_line(&mut write, json!({"type":"reloading"})).await;
        // Cut inside a two-byte character.
        write
            .write_all(b"{\"type\":\"text_delta\",\"text\":\"\xc3")
            .await
            .unwrap();
    }
    drop((read, write));

    if !interrupted {
        let daemon = tokio::spawn(async move { serve_next_daemon(&listener, 0, false).await });
        let ended = tokio::time::timeout(Duration::from_secs(10), prompt)
            .await
            .expect("the prompt never ended")
            .unwrap();
        // It reattached (the cut frame read as a disconnect) and found nothing to resume.
        let error = format!("{:#}", ended.expect_err("the prompt must fail, not finish"));
        assert!(error.ends_with(NOTHING_TO_RESUME), "{error}");
        assert!(
            !daemon.is_finished(),
            "the prompt sent its message again: {:?}",
            daemon.await
        );
        daemon.abort();
        return;
    }
    let continuation = tokio::time::timeout(
        Duration::from_secs(10),
        serve_next_daemon(&listener, drop_first, interrupted),
    )
    .await
    .expect("the prompt never sent its continuation to the next daemon");
    assert_eq!(continuation["content"], "");
    assert_eq!(
        continuation["system_reminder"],
        crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
    );

    let mut output = BufReader::new(capture);
    let mut text = String::new();
    let mut cancelled = 0;
    let result = loop {
        line.clear();
        tokio::time::timeout(Duration::from_secs(5), output.read_line(&mut line))
            .await
            .expect("the prompt never answered")
            .unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == 1 {
            break message;
        }
        if message["method"] == "_jcode/steer_update" {
            assert_eq!(message["params"]["clientId"], "pending");
            assert_eq!(message["params"]["status"], "cancelled");
            cancelled += 1;
        }
        if let Some(chunk) = message["params"]["update"]["content"]["text"].as_str() {
            text.push_str(chunk);
        }
    };
    assert_eq!(result["result"]["stopReason"], "end_turn", "{result}");
    assert_eq!(cancelled, 1);
    assert_eq!(text, "started continued");
    prompt.await.unwrap().unwrap();
    line.clear();
    tokio::time::timeout(Duration::from_secs(2), output.read_line(&mut line))
        .await
        .expect("the replacement connection must forward idle subagent completions")
        .unwrap();
    let update: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(update["method"], "_jcode/subagent");
    assert_eq!(update["params"]["subagentId"], "call1");
    assert_eq!(update["params"]["status"], "completed");
}

#[tokio::test]
async fn prompt_continues_on_the_daemon_that_replaces_a_reloading_one() {
    prompt_across_a_reload(0, true).await;
}

#[tokio::test]
async fn prompt_reconnects_again_when_the_continuation_finds_the_daemon_gone() {
    prompt_across_a_reload(1, true).await;
}

/// Without a request-scoped rejection the prompt cannot tell this from a turn
/// that ran and lost its end, so it fails rather than risk running twice.
#[tokio::test]
async fn prompt_a_reloading_daemon_rejected_fails_without_being_sent_again() {
    prompt_across_a_reload(0, false).await;
}

/// What the daemon did with the prompt before SIGTERM cut the running turn.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    /// Acknowledged only: the prompt still waits behind another turn.
    Acked,
    /// As `Acked`, and another client's turn started meanwhile.
    PeerTurnStarted,
    /// The prompt's own turn runs.
    Started,
    /// A wake prompt shows a turn the daemon started; no message was sent.
    Relayed,
}

/// SIGTERM cut a turn. The next daemon offers the recovery to every client
/// and another one's continuation holds the agent, so ours is refused as busy.
async fn losing_continuation(
    before: Before,
    daemon_stops_again: bool,
) -> (Vec<Value>, Result<()>, String) {
    let _env = crate::storage::lock_test_env();
    let _restore = RestoreSocket(jcode_env::var_os("JCODE_SOCKET"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reload.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    crate::env::set_var("JCODE_SOCKET", &path);
    let stream = crate::server::connect_socket(&path).await.unwrap();
    let (reader, writer) = stream.into_split();
    let (old, _) = listener.accept().await.unwrap();
    let session = Arc::new(
        DaemonSession::new("fixture".into(), reader, writer, 1)
            .with_working_dir(dir.path().to_path_buf()),
    );
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, mut capture) = tokio::io::duplex(1 << 20);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let sessions = runtime.sessions.clone();
    (sessions.lock().await).insert("fixture".into(), session.clone());
    session.prompt_running.store(true, Ordering::SeqCst);
    let mut text = "send the invoice".to_string();
    if before == Before::Relayed {
        let posted = Arc::new(std::sync::Mutex::new(String::new()));
        let post = posted.clone();
        runtime.wake_poster = Some(Arc::new(move |message| {
            *post.lock().unwrap() = message;
            Box::pin(async { Ok(()) })
        }));
        let event = serde_json::from_value(turn_started()).unwrap();
        assert!(runtime.hold_for_wake(&session, event).await.is_none());
        text = posted.lock().unwrap().clone();
    }
    let prompt =
        tokio::spawn(
            async move { (runtime.run_prompt(json!(1), session, text, vec![], None)).await },
        );
    let (read, mut write) = old.into_split();
    if before != Before::Relayed {
        let mut line = String::new();
        let mut read = BufReader::new(read);
        read.read_line(&mut line).await.unwrap();
        assert!(line.contains("send the invoice"), "{line}");
        let request: Value = serde_json::from_str(&line).unwrap();
        send_line(&mut write, json!({"type":"ack","id":request["id"]})).await;
        if before != Before::Acked {
            send_line(&mut write, turn_started()).await;
        }
        if before == Before::PeerTurnStarted {
            let turn = turn_started()["identity"].clone();
            let tag = json!({"type":"peer_user_message","content":"","turn":turn});
            send_line(&mut write, tag).await;
        }
    }
    drop(write);

    let sent = Arc::new(Mutex::new(Vec::<Value>::new()));
    let daemon = tokio::spawn({
        let sent = sent.clone();
        async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut read = BufReader::new(read);
                loop {
                    let mut line = String::new();
                    if read.read_line(&mut line).await.unwrap() == 0 {
                        break;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let id = request["id"].clone();
                    let mut sent = sent.lock().await;
                    let reply = match request["type"].as_str().unwrap() {
                        "subscribe" => {
                            let recovery = sent.is_empty().then(|| json!({"continuation_message":
                                crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()}));
                            send_line(
                                &mut write,
                                json!({"type":"history","id":1,"session_id":"fixture",
                                "messages":[{"role":"user","content":"send the invoice"}],
                                "reload_recovery":recovery}),
                            )
                            .await;
                            json!({"type":"done","id":1})
                        }
                        "get_model_catalog" => {
                            json!({"type":"history","id":id,"session_id":"fixture","messages":[]})
                        }
                        "set_tool_approval" => {
                            json!({"type":"error","id":0,"message":"unsupported"})
                        }
                        "message" => {
                            sent.push(request);
                            if sent.len() == 1 {
                                send_line(&mut write, json!({"type":"error","id":id,"retry_after_secs":1,"message":
                                    "Cannot handle message while the session is busy. Try again after the current turn finishes."})).await;
                                if daemon_stops_again {
                                    break;
                                }
                                json!({"type":"text_delta","text":"invoice sent"})
                            } else {
                                json!({"type":"done","id":id})
                            }
                        }
                        _ => json!({"type":"done","id":id}),
                    };
                    send_line(&mut write, reply).await;
                }
            }
        }
    });
    let ended = tokio::time::timeout(Duration::from_secs(20), prompt)
        .await
        .expect("the losing prompt never ended")
        .unwrap();
    daemon.abort();
    let mut shown = String::new();
    sessions.lock().await.clear();
    let read = tokio::io::AsyncReadExt::read_to_string(&mut capture, &mut shown);
    let _ = tokio::time::timeout(Duration::from_secs(1), read).await;
    let sent = std::mem::take(&mut *sent.lock().await);
    (sent, ended.map(|_| ()), shown)
}

/// The losing prompt asks again with the same continuation, never with its
/// own text, and shows the winner's turn until the daemon ends the replay.
#[tokio::test]
async fn busy_continuation_never_resends_the_original_prompt() {
    let (sent, ended, shown) = losing_continuation(Before::Started, false).await;
    ended.unwrap();
    assert_eq!(sent.len(), 2);
    for request in &sent {
        assert_eq!(request["content"], "", "the prompt runs a second time");
        assert_eq!(
            request["system_reminder"],
            crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
        );
    }
    assert!(shown.contains("invoice sent"), "{shown}");
    assert!(shown.contains("end_turn"), "{shown}");
}

/// The daemon stops again while the losing prompt waits, and the one after it
/// has nothing to resume: an honest error, no message.
#[tokio::test]
async fn losing_continuation_sends_nothing_after_another_daemon_stop() {
    let (sent, ended, _) = losing_continuation(Before::Started, true).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    let error = format!("{:#}", ended.unwrap_err());
    assert!(error.ends_with(NOTHING_TO_RESUME), "{error}");
}

/// The recovery belongs to the turn the prompt waited behind. Taking it would
/// report that turn's end as the prompt's own, and the prompt would be lost.
#[tokio::test]
async fn prompt_whose_turn_never_started_takes_no_continuation() {
    for before in [Before::Acked, Before::PeerTurnStarted] {
        let (sent, ended, _) = losing_continuation(before, false).await;
        assert!(sent.is_empty(), "{sent:?}");
        let error = format!("{:#}", ended.unwrap_err());
        assert!(error.ends_with(NOTHING_TO_RESUME), "{error}");
    }
}

/// The turn a wake prompt shows did start, so it continues.
#[tokio::test]
async fn relayed_turn_still_takes_its_continuation() {
    let (sent, ended, _) = losing_continuation(Before::Relayed, false).await;
    ended.unwrap();
    assert_eq!(sent.len(), 2);
}
