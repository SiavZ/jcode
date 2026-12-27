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
                    // A busy daemon can still be warming the account catalog on reattach.
                    json!({"type":"history","id":id,"session_id":"fixture","messages":[],
                        "provider_name":"Claude Code","provider_model":"shared",
                        "available_model_routes":[{"model":"shared","provider":"Claude Code",
                            "api_method":"claude-code","available":true,"detail":""}]})
                }
                "set_tool_approval" => json!({"type":"error","id":0,"message":"unsupported"}),
                "message" => {
                    if interrupted {
                        // Restored with the session: the steer the last daemon still queued.
                        send_line(
                            &mut write,
                            json!({"type":"soft_interrupt_injected","content":"also this",
                            "point":"D","client_ids":["pending"]}),
                        )
                        .await;
                    }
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
    let route = serde_json::from_value(json!({"model":"shared","provider":"Claude Code (work)",
        "api_method":"claude-code:work","available":true,"detail":""}))
    .unwrap();
    let selected = crate::provider::RouteSelection::from_model_route(&route);
    session.ui_state.lock().await.selected_route = Some(selected.clone());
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
        // A steer accepted just before shutdown waits in the queue the daemon persists.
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
    let mut injected = 0;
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
            assert_eq!(message["params"]["status"], "injected");
            injected += 1;
        }
        if let Some(chunk) = message["params"]["update"]["content"]["text"].as_str() {
            text.push_str(chunk);
        }
    };
    assert_eq!(result["result"]["stopReason"], "end_turn", "{result}");
    assert_eq!(injected, 1);
    assert_eq!(text, "started continued");
    prompt.await.unwrap().unwrap();
    let reattached = runtime.sessions.lock().await["fixture"].clone();
    assert_eq!(
        reattached.ui_state.lock().await.selected_route,
        Some(selected)
    );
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

#[path = "daemon_recovery_losing_tests.rs"]
mod losing;
