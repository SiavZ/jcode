//! Purpose: Check which interrupted turn a prompt continues when another client or the daemon got there first.
//! Invariants: The prompt's own text is never sent again, and the end of another turn is never reported as its own.
//! Outbound module/file tree:
//! src/cli/acp/daemon_recovery_losing_tests.rs
//! └── src/cli/acp/daemon_recovery_tests.rs
use super::*;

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

fn continuation() -> String {
    crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
}

async fn losing_continuation(
    before: Before,
    daemon_stops_again: bool,
) -> (Vec<Value>, Result<()>, String) {
    let offer = json!({"reload_recovery":{"continuation_message":continuation()}});
    losing_continuation_offered(before, daemon_stops_again, vec![offer]).await
}

/// SIGTERM cut a turn. The next daemon offers the recovery to every client
/// and another one's continuation holds the agent, so ours is refused as busy.
/// `offers`: what each daemon in turn adds to its attach History.
async fn losing_continuation_offered(
    before: Before,
    daemon_stops_again: bool,
    offers: Vec<Value>,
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
                            let mut history = json!({"type":"history","id":1,"session_id":"fixture",
                                "messages":[{"role":"user","content":"send the invoice"}]});
                            if let Some(Value::Object(offer)) = offers.get(sent.len()) {
                                history.as_object_mut().unwrap().extend(offer.clone());
                            }
                            send_line(&mut write, history).await;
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
        assert_eq!(request["system_reminder"], continuation());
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

/// F-B6-5: the cut turn is one the daemon started just before the prompt. Its
/// end is not the prompt's.
#[tokio::test]
async fn prompt_takes_no_continuation_of_the_daemons_own_turn() {
    let offer =
        json!({"reload_recovery":{"continuation_message":continuation(), "automatic":true}});
    let started = losing_continuation_offered(Before::Started, false, vec![offer.clone()]);
    let (sent, ended, _) = started.await;
    assert!(sent.is_empty(), "{sent:?}");
    let error = format!("{:#}", ended.unwrap_err());
    assert!(error.ends_with(NOTHING_TO_RESUME), "{error}");
    // A wake prompt shows exactly such a turn.
    let relayed = losing_continuation_offered(Before::Relayed, false, vec![offer]);
    let (sent, ended, _) = relayed.await;
    ended.unwrap();
    assert_eq!(sent.len(), 2);
}

/// F-B6-6: told busy while another prompt runs, then the daemon stops again.
/// The next offer belongs to the prompt's turn only if it names the same cut.
#[tokio::test]
async fn second_daemon_stop_continues_only_the_same_interrupted_turn() {
    let offer = |cut: &str| {
        json!({"reload_recovery":{"continuation_message":
        format!("{} (Interrupted turn {cut})", continuation())}})
    };
    let same = vec![offer("a1.a1"), offer("a1.b2")];
    let (sent, ended, _) = losing_continuation_offered(Before::Started, true, same).await;
    ended.unwrap();
    assert_eq!(sent.len(), 2, "{sent:?}");
    let other = vec![offer("a1.a1"), offer("b2.b2")];
    let (sent, ended, _) = losing_continuation_offered(Before::Started, true, other).await;
    assert_eq!(sent.len(), 1, "took another prompt's turn: {sent:?}");
    let error = format!("{:#}", ended.unwrap_err());
    assert!(error.ends_with(NOTHING_TO_RESUME), "{error}");
}

/// F-B6-3: the other client's continuation runs before this one reattaches.
/// The prompt follows it to its end instead of failing.
#[tokio::test]
async fn late_client_follows_a_continuation_that_already_runs() {
    let offer = json!({"activity":{"is_processing":true},
        "reload_recovery":{"continuation_message":continuation(), "accepted":true}});
    let (sent, ended, shown) =
        losing_continuation_offered(Before::Started, false, vec![offer]).await;
    ended.unwrap();
    assert_eq!(sent.len(), 2);
    assert!(shown.contains("invoice sent"), "{shown}");
}

/// R3D-4: the user closes the thread while the bridge reattaches. The daemon
/// sees that new connection as another client, so it must hear of the close.
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn a_close_while_the_bridge_reattaches_reaches_the_daemon() {
    let _env = crate::storage::lock_test_env();
    let _restore = RestoreSocket(jcode_env::var_os("JCODE_SOCKET"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("close.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    crate::env::set_var("JCODE_SOCKET", &path);
    let (reader, writer) = crate::server::connect_socket(&path)
        .await
        .unwrap()
        .into_split();
    drop(listener.accept().await.unwrap());
    let old = Arc::new(
        DaemonSession::new("fixture".into(), reader, writer, 1)
            .with_working_dir(dir.path().to_path_buf()),
    );
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, replies) = tokio::io::duplex(1 << 20);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    (runtime.sessions.lock().await).insert("fixture".into(), Arc::clone(&old));
    let reattach = tokio::spawn({
        let runtime = runtime.clone();
        async move { runtime.reattach_after_daemon_loss(&old, false).await }
    });
    let (mut read, mut write) = loop {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, write) = stream.into_split();
        let mut read = BufReader::new(read).lines();
        // The bridge first probes whether a daemon runs.
        if let Some(subscribe) = read.next_line().await.unwrap() {
            assert!(subscribe.contains("subscribe"), "{subscribe}");
            break (read, write);
        }
    };

    let close = JsonRpcMessage {
        id: Some(json!(2)),
        method: Some("session/close".into()),
        params: json!({"sessionId":"fixture"}),
    };
    runtime.handle_session_close(close).await.unwrap();
    let mut replies = BufReader::new(replies).lines();
    let answer_other = async {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            if let Some(line) = BufReader::new(read).lines().next_line().await.unwrap() {
                let request: Value = serde_json::from_str(&line).unwrap();
                send_line(&mut write, json!({"type":"done","id":request["id"]})).await;
            }
        }
    };
    tokio::select! {
        () = answer_other => {}
        reply = replies.next_line() => {
            let reply: Value = serde_json::from_str(&reply.unwrap().unwrap()).unwrap();
            assert_eq!(reply["result"], json!({}), "{reply}");
        }
    }

    let history = json!({"type":"history","id":1,"session_id":"fixture","messages":[]});
    send_line(&mut write, history).await;
    send_line(&mut write, json!({"type":"done","id":1})).await;
    let mut asked = Vec::new();
    while let Some(line) = read.next_line().await.unwrap() {
        let request: Value = serde_json::from_str(&line).unwrap();
        let id = request["id"].clone();
        let reply = match request["type"].as_str().unwrap() {
            "get_model_catalog" => {
                json!({"type":"history","id":id,"session_id":"fixture","messages":[]})
            }
            "set_tool_approval" => json!({"type":"error","id":0,"message":"unsupported"}),
            _ => json!({"type":"done","id":id}),
        };
        asked.push(request);
        // The bridge may already have hung up.
        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
    }
    assert!(reattach.await.unwrap().is_none());
    // Types only: a request can carry the environment with its credentials.
    let types: Vec<_> = asked.iter().map(|request| &request["type"]).collect();
    let last = asked.last().unwrap();
    assert_eq!(last["type"], "cancel", "the daemon was not told: {types:?}");
    assert_eq!(last["close"], "fixture");
}
