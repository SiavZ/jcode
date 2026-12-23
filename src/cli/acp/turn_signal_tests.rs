//! Purpose: Verify that `_jcode/turn` follows a daemon turn from its start to its real end.
//! Invariants: Protocol fixtures use private streams; no daemon, provider or T3 is contacted.
//! Outbound module/file tree:
//! src/cli/acp/turn_signal_tests.rs
//! ├── src/cli/acp/turn_signal.rs
//! └── src/cli/acp/wake_relay_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/turn_signal_tests.rs
//! └── src/cli/acp/wake_relay_tests.rs
use super::*;
use crate::cli::acp::turn_signal::TurnTracker;

fn scoped(turn_id: u64, event: ServerEvent) -> ServerEvent {
    ServerEvent::TurnEvent {
        identity: turn(turn_id),
        event: Box::new(event),
        usage_recovery: None,
    }
}

fn parked(turn_id: u64) -> ServerEvent {
    scoped(
        turn_id,
        ServerEvent::Error {
            id: 0,
            message: "usage limit".into(),
            retry_after_secs: Some(18_000),
            server_resumes: true,
        },
    )
}

fn done(turn_id: u64) -> ServerEvent {
    scoped(turn_id, ServerEvent::Done { id: 0 })
}

/// The daemon's attach state, or nested in its turn's scope the end of a
/// drained turn that published no terminal.
fn turn_state(generation: &str, turn_id: Option<u64>, latest_turn_id: u64) -> ServerEvent {
    ServerEvent::TurnState {
        session_id: "fixture".into(),
        runtime_generation: generation.into(),
        turn_id,
        latest_turn_id,
    }
}

fn drained(turn_id: u64) -> ServerEvent {
    scoped(turn_id, turn_state("runtime-test", None, turn_id))
}

fn task_started() -> ServerEvent {
    ServerEvent::Notification {
        from_session: "jcode".into(),
        from_name: None,
        notification_type: crate::protocol::NotificationType::Message {
            scope: Some("background".into()),
            channel: None,
            tldr: None,
        },
        message: "**Background task started** `bg1` · `shell: npm run dev`".into(),
    }
}

fn opt_in(runtime: &AcpRuntime) {
    let extensions = vec!["background_tasks".into(), "turns".into()];
    runtime.jcode_ext.set(extensions).unwrap();
}

/// A frame as one word: `running 3`, `text Woken.`, `response end_turn`.
fn label(frame: &Value) -> Option<String> {
    if frame["method"] == "_jcode/turn" {
        let params = &frame["params"];
        assert_eq!(params["sessionId"], "fixture");
        assert!(!params["turn"]["generation"].as_str().unwrap().is_empty());
        let state = params["state"].as_str().unwrap();
        assert_eq!(params.get("retryAfterSecs").is_some(), state == "waiting");
        return Some(format!(
            "{state} {}",
            params["turn"]["id"].as_str().unwrap()
        ));
    }
    if frame["id"] == 1 {
        let stop = frame["result"]["stopReason"].as_str().unwrap_or("error");
        return Some(format!("response {stop}"));
    }
    let text = update_text(frame);
    (!text.is_empty()).then(|| format!("text {text}"))
}

async fn expect(output: &mut BufReader<DuplexStream>, labels: &[&str]) {
    for expected in labels {
        let frame = acp_output(output, |frame| label(frame).is_some()).await;
        assert_eq!(label(&frame).unwrap(), *expected);
    }
}

/// No labelled frame for `wait`.
async fn silent(output: &mut BufReader<DuplexStream>, wait: Duration) {
    let frame = tokio::time::timeout(wait, async {
        loop {
            let mut line = String::new();
            assert_ne!(output.read_line(&mut line).await.unwrap(), 0);
            if let Some(label) = label(&serde_json::from_str(&line).unwrap()) {
                return label;
            }
        }
    })
    .await;
    assert!(frame.is_err(), "unexpected {frame:?}");
}

const QUIET: Duration = Duration::from_millis(200);

#[tokio::test]
async fn a_silent_turn_stays_running_until_its_own_end() {
    let (runtime, _session, _daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, scoped(3, text("Building."))).await;
    expect(&mut output, &["running 3", "text Building."]).await;
    // An unscoped end answers some control request, not this turn.
    emit(&mut write, ServerEvent::Done { id: 9 }).await;
    // T3 used to end the follow-up after three quiet seconds.
    silent(&mut output, Duration::from_millis(3_300)).await;
    emit(&mut write, scoped(3, text("Built."))).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["text Built.", "ended 3"]).await;
}

#[tokio::test]
async fn a_superseded_turn_ends_when_it_drained_and_cannot_end_the_next_one() {
    let (runtime, _session, _daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, scoped(3, text("Old."))).await;
    emit(&mut write, drained(3)).await;
    emit(&mut write, started(4)).await;
    emit(&mut write, done(3)).await;
    emit(&mut write, scoped(3, text("Late."))).await;
    expect(
        &mut output,
        &[
            "running 3",
            "text Old.",
            "ended 3",
            "running 4",
            "text Late.",
        ],
    )
    .await;
    // An older daemon never ends a superseded turn: its successor does.
    emit(&mut write, started(5)).await;
    expect(&mut output, &["ended 4", "running 5"]).await;
    silent(&mut output, QUIET).await;
}

#[tokio::test]
async fn a_client_that_did_not_opt_in_sees_nothing_new() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = hosted(true).await;
    runtime
        .jcode_ext
        .set(vec!["background_tasks".into()])
        .unwrap();
    for event in [started(3), scoped(3, text("Woken.")), parked(3), done(3)] {
        emit(&mut write, event).await;
    }
    expect(&mut output, &["text Woken."]).await;
    emit(&mut write, started(4)).await;
    let mut line = String::new();
    while let Ok(read) = tokio::time::timeout(QUIET, output.read_line(&mut line)).await {
        read.unwrap();
    }
    assert!(!line.contains("_jcode/turn"), "{line}");
    cancel(&runtime).await;
    no_daemon_request(&mut daemon).await;
    assert!(session.open_turn().is_none());
}

/// T3 drops a report whose `retryAfterSecs` is null and reads a 1 to 20 digit id.
#[tokio::test]
async fn a_wait_without_a_known_reset_leaves_the_key_out() {
    let (runtime, _session, _daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    let wait = ServerEvent::Error {
        id: 0,
        message: "usage limit".into(),
        retry_after_secs: None,
        server_resumes: true,
    };
    emit(&mut write, scoped(u64::MAX, wait)).await;
    let frame = acp_output(&mut output, |frame| frame["method"] == "_jcode/turn").await;
    assert_eq!(
        frame["params"],
        json!({
            "sessionId": "fixture",
            "turn": {
                "generation": turn(1).runtime_generation,
                "id": "18446744073709551615",
            },
            "state": "waiting",
        })
    );
}

#[tokio::test]
async fn a_prompts_turn_ends_before_its_response() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    let task = prompt(&runtime, &session, "hello");
    let id = daemon_request(&mut daemon).await.id();
    emit(&mut write, started(3)).await;
    emit(&mut write, scoped(3, text("Hi."))).await;
    emit(&mut write, scoped(3, ServerEvent::Done { id })).await;
    task.await.unwrap().unwrap();
    expect(
        &mut output,
        &["running 3", "text Hi.", "ended 3", "response end_turn"],
    )
    .await;
}

/// The daemon resumes a parked turn under the same identity with no
/// `turn_started`. T3 tracks another task, so only a wake prompt shows it.
#[tokio::test]
async fn a_parked_turn_waits_and_its_resume_is_shown_once() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let first = posted(&mut thread).await;
    expect(&mut output, &["running 3"]).await;
    let task = prompt(&runtime, &session, &t3_prompt(&first));
    emit(&mut write, scoped(3, text("Half."))).await;
    emit(&mut write, parked(3)).await;
    task.await.unwrap().unwrap();
    expect(&mut output, &["text Half.", "waiting 3", "response error"]).await;
    silent(&mut output, QUIET).await;
    assert!(thread.try_recv().is_err(), "a wait alone starts nothing");

    emit(&mut write, scoped(3, text("Other half."))).await;
    let second = posted(&mut thread).await;
    expect(&mut output, &["running 3"]).await;
    let task = prompt(&runtime, &session, &t3_prompt(&second));
    expect(&mut output, &["text Other half."]).await;
    emit(&mut write, done(3)).await;
    task.await.unwrap().unwrap();
    expect(&mut output, &["ended 3", "response end_turn"]).await;
    assert!(thread.try_recv().is_err(), "the resume was posted twice");
    no_daemon_request(&mut daemon).await;
}

#[tokio::test]
async fn a_held_turn_ends_after_its_replay() {
    let (runtime, session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(3, text("Woken."))).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["running 3"]).await;
    silent(&mut output, QUIET).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    task.await.unwrap().unwrap();
    expect(
        &mut output,
        &["text Woken.", "ended 3", "response end_turn"],
    )
    .await;
}

#[tokio::test]
async fn a_held_turn_no_prompt_takes_still_ends_and_keeps_its_output() {
    let (runtime, session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(3, text("Woken."))).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["running 3", "ended 3"]).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    task.await.unwrap().unwrap();
    expect(&mut output, &["text Woken.", "response end_turn"]).await;
}

async fn cancel(runtime: &AcpRuntime) {
    runtime
        .handle_session_cancel(JsonRpcMessage {
            id: None,
            method: Some("session/cancel".into()),
            params: json!({"sessionId":"fixture"}),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn stop_cancels_the_open_turn_without_a_prompt_and_only_that_turn() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    cancel(&runtime).await;
    no_daemon_request(&mut daemon).await;
    for (id, waiting) in [(3, false), (4, true)] {
        emit(&mut write, started(id)).await;
        expect(&mut output, &[&format!("running {id}")]).await;
        if waiting {
            emit(&mut write, parked(id)).await;
            let shown = acp_output(&mut output, |v| v["params"]["state"] == "waiting").await;
            assert_eq!(shown["params"]["retryAfterSecs"], 18_000);
        }
        cancel(&runtime).await;
        let Request::Cancel { turn: named, .. } = daemon_request(&mut daemon).await else {
            panic!("expected a cancel");
        };
        assert_eq!(named, Some(turn(id)));
        // The next prompt must not start out cancelled.
        assert!(!session.cancel_requested.load(Ordering::SeqCst));
        emit(&mut write, scoped(id, ServerEvent::Interrupted)).await;
        emit(&mut write, drained(id)).await;
        let ended = acp_output(&mut output, |v| v["params"]["state"] == "ended").await;
        assert_eq!(label(&ended).unwrap(), format!("ended {id}"));
    }
    cancel(&runtime).await;
    no_daemon_request(&mut daemon).await;
}

#[tokio::test]
async fn a_lost_daemon_nobody_replaces_ends_the_turn() {
    let (runtime, _session, daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    expect(&mut output, &["running 3"]).await;
    // The fixture has no working directory, so it is not attached again.
    drop((daemon, write));
    expect(&mut output, &["ended 3"]).await;
}

/// Attach over the hosted session to a daemon that answers with `states`.
async fn reattached(runtime: &AcpRuntime, states: Vec<ServerEvent>) -> WriteHalf {
    let (client, peer) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let (read, mut write) = peer.into_split();
    let mut read = BufReader::new(read);
    let peer = tokio::spawn(async move {
        loop {
            let id = match daemon_request(&mut read).await {
                Request::Subscribe { id, .. } => {
                    for state in &states {
                        emit(&mut write, state.clone()).await;
                    }
                    id
                }
                Request::GetModelCatalog { id, .. } => {
                    let line =
                        json!({"type":"history","id":id,"session_id":"fixture","messages":[]});
                    write
                        .write_all(format!("{line}\n").as_bytes())
                        .await
                        .unwrap();
                    return write;
                }
                other => other.id(),
            };
            emit(&mut write, ServerEvent::Done { id }).await;
        }
    });
    let session = runtime
        .attach_existing_session_connected(
            "fixture".into(),
            PathBuf::from("/acp-test"),
            false,
            Default::default(),
            reader,
            writer,
        )
        .await
        .unwrap();
    let session = Arc::new(session);
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    runtime.spawn_idle_events(session);
    peer.await.unwrap()
}

#[tokio::test]
async fn reattach_reconciles_the_turn_the_client_knows() {
    let other = |event| ServerEvent::TurnEvent {
        identity: crate::protocol::TurnIdentity {
            runtime_generation: "runtime-next".into(),
            turn_id: 1,
        },
        event: Box::new(event),
        usage_recovery: None,
    };
    // A dropped connection would be attached again, over the real socket.
    let mut connected = Vec::new();
    for (states, shown, after, ended) in [
        // The same turn still runs: nothing to say until it ends.
        (
            vec![turn_state("runtime-test", Some(3), 3)],
            vec![],
            done(3),
            "ended 3",
        ),
        // It ended meanwhile. What the lost connection still had queued is stale.
        (
            vec![turn_state("runtime-test", None, 3)],
            vec!["ended 3"],
            done(3),
            "",
        ),
        // Another runtime runs its own turn, whose id starts over.
        (
            vec![turn_state("runtime-next", Some(1), 1)],
            vec!["ended 3", "running 1"],
            other(ServerEvent::Done { id: 0 }),
            "ended 1",
        ),
        // An older daemon names no turn.
        (vec![], vec!["ended 3"], done(3), ""),
    ] {
        let (runtime, _session, _daemon, mut write, mut output, _thread) = hosted(true).await;
        opt_in(&runtime);
        emit(&mut write, started(3)).await;
        expect(&mut output, &["running 3"]).await;
        let mut next = reattached(&runtime, states).await;
        expect(&mut output, &shown).await;
        silent(&mut output, QUIET).await;
        emit(&mut next, after).await;
        if ended.is_empty() {
            silent(&mut output, QUIET).await;
        } else {
            expect(&mut output, &[ended]).await;
        }
        connected.push(next);
    }
}

#[tokio::test]
async fn a_parked_turn_stays_waiting_across_a_reattach() {
    let (runtime, _session, _daemon, mut write, mut output, _thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, parked(3)).await;
    acp_output(&mut output, |v| v["params"]["state"] == "waiting").await;
    // The daemon only knows the turn is active, not that it is parked.
    let state = turn_state("runtime-test", Some(3), 3);
    let mut next = reattached(&runtime, vec![state]).await;
    let mut line = String::new();
    while let Ok(read) = tokio::time::timeout(QUIET, output.read_line(&mut line)).await {
        read.unwrap();
    }
    assert!(!line.contains("_jcode/turn"), "{line}");
    emit(&mut next, scoped(3, text("Resumed."))).await;
    expect(&mut output, &["running 3", "text Resumed."]).await;
}

#[test]
fn a_replaced_runtime_and_an_ended_turn_never_reopen() {
    let mut tracker = TurnTracker::default();
    let next = |event| ServerEvent::TurnEvent {
        identity: crate::protocol::TurnIdentity {
            runtime_generation: "runtime-next".into(),
            turn_id: 1,
        },
        event: Box::new(event),
        usage_recovery: None,
    };
    let mut signals = |event| {
        let events = tracker.frame(event).into_iter();
        events.filter(turn_signal::is_signal).count()
    };
    assert_eq!(signals(started(3)), 1);
    assert_eq!(signals(scoped(3, text("x"))), 0);
    assert_eq!(signals(next(text("y"))), 2, "ended 3, running 1");
    for stale in [started(4), scoped(3, text("x")), done(3)] {
        assert_eq!(signals(stale), 0);
    }
    assert_eq!(signals(next(ServerEvent::Interrupted)), 1);
    for late in [next(text("z")), next(ServerEvent::Done { id: 0 })] {
        assert_eq!(signals(late), 0);
    }
}
