//! Purpose: Verify that a turn the daemon starts between prompts is held for T3 and replayed by its wake prompt.
//! Invariants: Protocol fixtures use private streams; the T3 poster is a channel, nothing is spawned.
//! Outbound module/file tree:
//! src/cli/acp/wake_relay_tests.rs
//! └── src/cli/acp/mode_permission_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/wake_relay_tests.rs
//! └── src/cli/acp/mode_permission_tests.rs
use super::*;

fn turn(turn_id: u64) -> crate::protocol::TurnIdentity {
    crate::protocol::TurnIdentity {
        runtime_generation: "runtime-test".into(),
        turn_id,
    }
}

fn turn_started() -> ServerEvent {
    started(3)
}

fn started(turn_id: u64) -> ServerEvent {
    ServerEvent::TurnStarted {
        identity: turn(turn_id),
    }
}

fn text(text: &str) -> ServerEvent {
    ServerEvent::TextDelta { text: text.into() }
}

/// A fixture whose between-turn reader runs and whose T3 thread is a channel.
async fn hosted(
    post_ok: bool,
) -> (
    AcpRuntime,
    Arc<DaemonSession>,
    BufReader<ReadHalf>,
    WriteHalf,
    BufReader<DuplexStream>,
    tokio::sync::mpsc::UnboundedReceiver<String>,
) {
    let (mut runtime, session, daemon, write, output) = fixture();
    let (posted, thread) = tokio::sync::mpsc::unbounded_channel();
    runtime.wake_poster = Some(Arc::new(move |message| {
        let _ = posted.send(message);
        Box::pin(async move {
            anyhow::ensure!(post_ok, "token revoked");
            Ok(())
        })
    }));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    runtime.spawn_idle_events(session.clone());
    (runtime, session, daemon, write, output, thread)
}

async fn posted(thread: &mut tokio::sync::mpsc::UnboundedReceiver<String>) -> String {
    tokio::time::timeout(Duration::from_secs(5), thread.recv())
        .await
        .expect("no wake posted to T3")
        .unwrap()
}

/// T3 sends the posted message back wrapped in its own instruction blocks.
fn t3_prompt(message: &str) -> String {
    format!(
        "<t3_code_instructions>\nUse send_to_user.\n</t3_code_instructions>\n<runtime_info>\nthread\n</runtime_info>\n\n{message}"
    )
}

/// T3's shape for the first prompt of a session, which closes the message in a
/// `<user_request>` block and adds more blocks after it
/// (`t3AcpPromptWithInstructions` in provider-core).
fn t3_first_prompt(message: &str) -> String {
    format!(
        "<t3_code_instructions>\nUse send_to_user.\n</t3_code_instructions>\n\n<user_request>\n{message}\n</user_request>\n\n<runtime_info>\nthread\n</runtime_info>"
    )
}

fn update_text(frame: &Value) -> &str {
    frame["params"]["update"]["content"]["text"]
        .as_str()
        .unwrap_or_default()
}

async fn no_daemon_request(daemon: &mut BufReader<ReadHalf>) {
    let mut line = String::new();
    let sent = tokio::time::timeout(Duration::from_millis(300), daemon.read_line(&mut line)).await;
    assert!(sent.is_err(), "unexpected daemon request: {line}");
}

#[tokio::test]
async fn wake_prompt_replays_the_held_turn_and_streams_it_to_its_end() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    let message = posted(&mut thread).await;
    assert!(message.contains("[jcode-wake:"), "{message}");
    emit(&mut write, text("Checking the push.")).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    let replayed = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&replayed), "Checking the push.");
    emit(&mut write, text(" It passed.")).await;
    let live = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&live), " It passed.");
    emit(&mut write, ServerEvent::Done { id: 0 }).await;
    task.await.unwrap().unwrap();
    let result = acp_output(&mut output, |v| v["id"] == 1).await;
    assert_eq!(result["result"]["stopReason"], "end_turn");
    // The wake prompt is never sent to the daemon as a user message.
    no_daemon_request(&mut daemon).await;
}

#[tokio::test]
async fn wake_prompt_for_a_finished_turn_replays_it_and_ends() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    let message = posted(&mut thread).await;
    emit(&mut write, text("Push finished.")).await;
    emit(&mut write, ServerEvent::Done { id: 0 }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    let replayed = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&replayed), "Push finished.");
    task.await.unwrap().unwrap();
    let result = acp_output(&mut output, |v| v["id"] == 1).await;
    assert_eq!(result["result"]["stopReason"], "end_turn");
    no_daemon_request(&mut daemon).await;
}

#[tokio::test]
async fn a_failed_post_streams_the_turn_as_before() {
    let (_runtime, _session, _daemon, mut write, mut output, mut thread) = hosted(false).await;
    emit(&mut write, turn_started()).await;
    posted(&mut thread).await;
    emit(&mut write, text("Woken.")).await;
    let update = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&update), "Woken.");
}

#[tokio::test]
async fn another_prompt_shows_the_held_turn_and_its_late_wake_prompt_does_nothing() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    let message = posted(&mut thread).await;
    emit(&mut write, text("Background result.")).await;
    emit(&mut write, ServerEvent::Done { id: 0 }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    // The user writes before T3 delivers the wake prompt.
    let task = prompt(&runtime, &session, "what happened?");
    let held = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&held), "Background result.");
    let Request::Message { id, content, .. } = daemon_request(&mut daemon).await else {
        panic!("the user's prompt is sent");
    };
    assert_eq!(content, "what happened?");
    emit(&mut write, ServerEvent::Done { id }).await;
    task.await.unwrap().unwrap();
    acp_output(&mut output, |v| v["id"] == 1).await;
    // The wake prompt T3 queued behind it finds its turn already shown.
    let late = prompt(&runtime, &session, &t3_prompt(&message));
    late.await.unwrap().unwrap();
    let result = acp_output(&mut output, |v| v["id"] == 1).await;
    assert_eq!(result["result"]["stopReason"], "end_turn");
    no_daemon_request(&mut daemon).await;
}

/// A wake announcement for a turn no longer held, built from the relay's own
/// constants: a test never writes the marker as a literal.
fn announcement() -> String {
    format!("{} {}orphan]", wake_relay::ANNOUNCEMENT, wake_relay::MARKER)
}

/// The turn a prompt sent to the daemon runs and answers normally.
async fn runs_normally(
    runtime: &AcpRuntime,
    session: &Arc<DaemonSession>,
    daemon: &mut BufReader<ReadHalf>,
    write: &mut WriteHalf,
    output: &mut BufReader<DuplexStream>,
    asked: &str,
) {
    let task = prompt(runtime, session, asked);
    let Request::Message { id, content, .. } = daemon_request(daemon).await else {
        panic!("the prompt is sent to the daemon");
    };
    assert_eq!(content, asked);
    emit(write, text("A wake marker announces a turn.")).await;
    let update = acp_output(output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&update), "A wake marker announces a turn.");
    emit(write, ServerEvent::Done { id }).await;
    task.await.unwrap().unwrap();
    let result = acp_output(output, |v| v["id"] == 1).await;
    assert_eq!(result["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn a_prompt_that_only_quotes_a_wake_marker_runs_and_answers() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = hosted(true).await;
    let asked = format!("what is {}old] in my transcript?", wake_relay::MARKER);
    runs_normally(
        &runtime,
        &session,
        &mut daemon,
        &mut write,
        &mut output,
        &asked,
    )
    .await;
}

#[tokio::test]
async fn a_prompt_that_asks_about_a_pasted_wake_announcement_runs_and_answers() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = hosted(true).await;
    // The natural reaction to the pseudo message: paste it back and ask.
    let asked = t3_first_prompt(&format!("{} <- what is this?", announcement()));
    runs_normally(
        &runtime,
        &session,
        &mut daemon,
        &mut write,
        &mut output,
        &asked,
    )
    .await;
}

#[tokio::test]
async fn a_wake_announcement_whose_turn_is_gone_ends_without_asking_the_daemon() {
    // A daemon restart lost the held turn, but T3 still delivers its wake prompt.
    // After a restart that is the session's first prompt, so it is wrapped.
    for wrap in [t3_prompt, t3_first_prompt] {
        let (runtime, session, mut daemon, _write, mut output, _thread) = hosted(true).await;
        let task = prompt(&runtime, &session, &wrap(&announcement()));
        task.await.unwrap().unwrap();
        let result = acp_output(&mut output, |v| v["id"] == 1).await;
        assert_eq!(result["result"]["stopReason"], "end_turn");
        no_daemon_request(&mut daemon).await;
    }
}

/// What `ToolApproval` request `r{n}` the daemon got back: (allow, defer).
async fn approval_answer(daemon: &mut BufReader<ReadHalf>, n: u32) -> (bool, bool) {
    let Request::ToolApprovalResponse {
        request_id,
        allow,
        defer,
        ..
    } = daemon_request(daemon).await
    else {
        panic!("expected an approval answer");
    };
    assert_eq!(request_id, format!("r{n}"));
    (allow, defer)
}

fn allow_once(request: &Value) -> String {
    json!({"jsonrpc":"2.0","id":request["id"],
        "result":{"outcome":{"outcome":"selected","optionId":"allow_once"}}})
    .to_string()
}

#[tokio::test]
async fn an_opted_in_client_sees_the_turn_stream_with_no_post() {
    let (runtime, _session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    runtime
        .jcode_ext
        .set(vec!["background_tasks".into()])
        .unwrap();
    emit(&mut write, turn_started()).await;
    emit(&mut write, text("Build passed.")).await;
    let update = acp_output(&mut output, |v| v["method"] == "session/update").await;
    assert_eq!(update_text(&update), "Build passed.");
    assert!(thread.try_recv().is_err(), "no wake posted to T3");
}

#[tokio::test]
async fn an_opted_in_client_still_gets_a_wake_while_a_reported_task_runs() {
    let (runtime, _session, _daemon, mut write, _output, mut thread) = hosted(true).await;
    runtime
        .jcode_ext
        .set(vec!["background_tasks".into()])
        .unwrap();
    emit(
        &mut write,
        ServerEvent::Notification {
            from_session: "jcode".into(),
            from_name: None,
            notification_type: crate::protocol::NotificationType::Message {
                scope: Some("background".into()),
                channel: None,
                tldr: None,
            },
            message: "**Background task started** `bg1` · `shell: npm run dev`".into(),
        },
    )
    .await;
    emit(&mut write, turn_started()).await;
    // T3 drops reply text while a task it tracks runs: the relay shows the turn.
    assert!(posted(&mut thread).await.contains("[jcode-wake:"));
}

#[tokio::test]
async fn an_approval_held_with_a_wake_is_asked_in_its_wake_prompt() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    let message = posted(&mut thread).await;
    emit(&mut write, write_approval(1)).await;
    no_daemon_request(&mut daemon).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert_eq!(request["params"]["toolCall"]["toolCallId"], "call-1");
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(&mut daemon, 1).await, (true, false));
    emit(&mut write, ServerEvent::Done { id: 0 }).await;
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_approval_held_with_a_wake_nobody_takes_is_rejected() {
    let (_runtime, session, mut daemon, mut write, _output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    posted(&mut thread).await;
    emit(&mut write, write_approval(1)).await;
    // Never run unasked: the session's own policy would allow it.
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
    // The late wake prompt does not ask again.
    let held = session.wake.lock().unwrap();
    assert!(
        held.as_ref()
            .unwrap()
            .events
            .iter()
            .all(|event| !matches!(event, ServerEvent::ToolApproval { .. }))
    );
}

/// What T3's jcode flavor replies to `session/request_permission` with no run
/// open, in every runtime mode: its handler fails and only this reaches us.
fn t3_no_run(request: &Value) -> String {
    json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32603,
        "message":"ACP request handler failed for method 'session/request_permission'"}})
    .to_string()
}

async fn opted_in(
    post_ok: bool,
) -> (
    AcpRuntime,
    Arc<DaemonSession>,
    BufReader<ReadHalf>,
    WriteHalf,
    BufReader<DuplexStream>,
    tokio::sync::mpsc::UnboundedReceiver<String>,
) {
    let fixture = hosted(post_ok).await;
    fixture
        .0
        .jcode_ext
        .set(vec!["background_tasks".into()])
        .unwrap();
    fixture
}

#[tokio::test]
async fn an_opted_in_client_t3_cannot_show_an_approval_to_gets_it_in_a_wake_prompt() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    // T3 has a run open, or (with `wakeOnDetachedRequest`) opens one: it answers in place.
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    // T3 cancels a detached request that names any other session.
    assert_eq!(request["params"]["sessionId"], "fixture");
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(&mut daemon, 1).await, (true, false));
    // None is: T3 fails the request, so a wake carries it, with no retry.
    emit(&mut write, write_approval(2)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    let message = posted(&mut thread).await;
    no_daemon_request(&mut daemon).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    let asked = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert_eq!(asked["params"]["toolCall"]["toolCallId"], "call-2");
    assert!(runtime.route_client_response(&allow_once(&asked)));
    assert_eq!(approval_answer(&mut daemon, 2).await, (true, false));
    emit(&mut write, ServerEvent::Done { id: 0 }).await;
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_approval_t3_could_not_show_is_rejected_when_no_wake_takes_it() {
    // The wake is posted but its prompt never comes.
    let (runtime, _session, mut daemon, mut write, mut output, mut thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    posted(&mut thread).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
}

/// T3 holds a detached request until a run it opens shows it, and never
/// answers when that run fails to start. The daemon turn waited on it forever.
#[tokio::test]
async fn an_approval_t3_holds_with_no_run_open_is_rejected() {
    let (_runtime, _session, mut daemon, mut write, mut output, mut thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    emit(&mut write, write_approval(1)).await;
    acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    // Never answered, and no prompt opens: held with a wake, then rejected.
    posted(&mut thread).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
}

#[tokio::test]
async fn an_approval_t3_could_not_show_is_rejected_when_no_wake_can_be_posted() {
    let (runtime, _session, mut daemon, mut write, mut output, mut thread) = opted_in(false).await;
    emit(&mut write, turn_started()).await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    posted(&mut thread).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
}

#[tokio::test]
async fn another_clients_turn_is_never_sent_to_t3_for_approval() {
    let (_runtime, session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    // A TUI attached to the same session starts a turn.
    emit(&mut write, turn_started()).await;
    emit(&mut write, peer_message()).await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    let asked = tokio::time::timeout(
        Duration::from_millis(300),
        acp_output(&mut output, |v| v["method"] == "session/request_permission"),
    )
    .await;
    assert!(asked.is_err(), "T3 was asked: {asked:?}");
    // The next turn the daemon starts is no longer the TUI's.
    emit(&mut write, turn_end(ServerEvent::Done { id: 9 })).await;
    emit(&mut write, started(4)).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!session.in_peer_turn());
}

/// An event of the running turn, as the daemon fans it out to every client.
fn turn_end(event: ServerEvent) -> ServerEvent {
    turn_event(3, event)
}

fn turn_event(turn_id: u64, event: ServerEvent) -> ServerEvent {
    ServerEvent::TurnEvent {
        identity: turn(turn_id),
        usage_recovery: None,
        event: Box::new(event),
    }
}

/// The daemon's note that a TUI started turn 3.
fn peer_message() -> ServerEvent {
    ServerEvent::PeerUserMessage {
        session_id: None,
        content: "push it".into(),
        turn: Some(turn(3)),
    }
}

async fn t3_not_asked(output: &mut BufReader<DuplexStream>) {
    let asked = tokio::time::timeout(
        Duration::from_millis(300),
        acp_output(output, |v| v["method"] == "session/request_permission"),
    )
    .await;
    assert!(asked.is_err(), "T3 was asked: {asked:?}");
}

#[tokio::test]
async fn the_reply_to_a_deferred_approval_does_not_end_another_clients_turn() {
    let (_runtime, _session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    emit(&mut write, peer_message()).await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    // The daemon acknowledges our answer with a bare Done; the TUI's turn runs on.
    emit(&mut write, ServerEvent::Done { id: 2 }).await;
    emit(&mut write, write_approval(2)).await;
    assert_eq!(approval_answer(&mut daemon, 2).await, (false, true));
    t3_not_asked(&mut output).await;
}

#[tokio::test]
async fn another_clients_cancelled_turn_hands_later_turns_back_to_t3() {
    let (runtime, _session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    emit(&mut write, peer_message()).await;
    // The TUI's cancel aborts its turn: only the TUI gets the Done. The
    // daemon says TurnStopped before the turn stops, so it can still ask.
    emit(
        &mut write,
        turn_event(
            3,
            ServerEvent::TurnStopped {
                reason: crate::protocol::TurnStopReason::Interrupted,
                message: "The turn was interrupted by a cancellation request.".into(),
                provider_stop_reason: None,
            },
        ),
    )
    .await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    // A background task wakes the session later: T3 asks, nothing runs unasked.
    emit(&mut write, started(4)).await;
    emit(&mut write, write_approval(2)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(&mut daemon, 2).await, (true, false));
}

/// The daemon's answer to approval `r{n}` while a prompt waits on "busy":
/// the prompt's retries are refused again on the way.
async fn queued_answer(
    daemon: &mut BufReader<ReadHalf>,
    write: &mut WriteHalf,
    n: u32,
) -> (bool, bool) {
    loop {
        match daemon_request(daemon).await {
            Request::Message { id, .. } => emit(write, busy(id)).await,
            Request::ToolApprovalResponse {
                request_id,
                allow,
                defer,
                ..
            } => {
                assert_eq!(request_id, format!("r{n}"));
                return (allow, defer);
            }
            other => panic!("unexpected daemon request: {other:?}"),
        }
    }
}

fn busy(id: u64) -> ServerEvent {
    ServerEvent::Error {
        id,
        message: "Already processing a message".into(),
        retry_after_secs: None,
        server_resumes: false,
    }
}

#[tokio::test]
async fn a_daemon_turn_a_t3_prompt_queues_behind_is_asked_or_rejected() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    // The user's message waits on "busy" behind a background turn.
    emit(&mut write, turn_started()).await;
    let task = prompt(&runtime, &session, "what is it doing?");
    let Request::Message { id, .. } = daemon_request(&mut daemon).await else {
        panic!("expected the prompt");
    };
    emit(&mut write, busy(id)).await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(
        queued_answer(&mut daemon, &mut write, 1).await,
        (true, false)
    );
    // T3 could not show it: rejected, never left to the session's policy.
    emit(&mut write, write_approval(2)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    assert_eq!(
        queued_answer(&mut daemon, &mut write, 2).await,
        (false, false)
    );
    task.abort();
}

#[tokio::test]
async fn a_finished_tui_turn_announced_late_does_not_take_t3s_own_approvals() {
    let (runtime, session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    // A TUI turn fails at once; the daemon announces it only afterwards.
    emit(&mut write, turn_started()).await;
    emit(
        &mut write,
        turn_end(ServerEvent::Error {
            id: 0,
            message: "provider failed".into(),
            retry_after_secs: None,
            server_resumes: false,
        }),
    )
    .await;
    emit(&mut write, peer_message()).await;
    // T3's own prompt: its gated call is asked, never left to the session's policy.
    let task = prompt(&runtime, &session, "push the fix");
    let Request::Message { id, .. } = daemon_request(&mut daemon).await else {
        panic!("expected the prompt");
    };
    emit(&mut write, started(4)).await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(&mut daemon, 1).await, (true, false));
    emit(&mut write, turn_event(4, ServerEvent::Done { id })).await;
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_untagged_peer_message_from_an_older_daemon_leaves_the_approval_to_t3() {
    let (runtime, _session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    // Ownership cannot be proved: ask T3 rather than run it unasked.
    emit(
        &mut write,
        ServerEvent::PeerUserMessage {
            session_id: None,
            content: "push it".into(),
            turn: None,
        },
    )
    .await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(&mut daemon, 1).await, (true, false));
}

#[tokio::test]
async fn a_tui_voice_soft_interrupt_turn_keeps_t3_out_of_its_approvals() {
    // A TUI voice soft interrupt starts a turn on the idle session: the daemon
    // shows the prompt as SoftInterruptInjected and sends only the tag.
    let (_runtime, _session, mut daemon, mut write, mut output, _thread) = opted_in(true).await;
    emit(&mut write, turn_started()).await;
    emit(
        &mut write,
        ServerEvent::SoftInterruptInjected {
            content: "push it".into(),
            display_role: Some("jarvis_user".into()),
            point: "turn_start".into(),
            tools_skipped: None,
            client_ids: Vec::new(),
        },
    )
    .await;
    emit(
        &mut write,
        ServerEvent::PeerUserMessage {
            session_id: None,
            content: String::new(),
            turn: Some(turn(3)),
        },
    )
    .await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    t3_not_asked(&mut output).await;
}

#[tokio::test]
async fn a_relayed_turn_whose_wake_failed_rejects_what_t3_cannot_show() {
    // A T3 without `_jcode/background_tasks`, whose wake post fails.
    let (runtime, _session, mut daemon, mut write, mut output, mut thread) = hosted(false).await;
    emit(&mut write, turn_started()).await;
    posted(&mut thread).await;
    emit(&mut write, write_approval(1)).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    // The approval's own wake fails too: rejected, never left to the session's policy.
    posted(&mut thread).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
}

#[tokio::test]
async fn a_wake_prompt_that_adopts_another_clients_turn_does_not_ask_t3() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    // TurnStarted comes before the TUI's PeerUserMessage, so a wake is posted.
    emit(&mut write, turn_started()).await;
    let message = posted(&mut thread).await;
    emit(&mut write, peer_message()).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    tokio::time::sleep(Duration::from_millis(100)).await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    t3_not_asked(&mut output).await;
    emit(&mut write, turn_end(ServerEvent::Done { id: 0 })).await;
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_relayed_wake_does_not_hold_another_clients_approval() {
    let (_runtime, session, mut daemon, mut write, _output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    posted(&mut thread).await;
    emit(&mut write, peer_message()).await;
    emit(&mut write, write_approval(1)).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, true));
    let held = session.wake.lock().unwrap();
    assert!(
        held.as_ref()
            .unwrap()
            .events
            .iter()
            .all(|event| !matches!(event, ServerEvent::ToolApproval { .. }))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_post_reports_the_mcp_reason() {
    let mut command = jcode_env::tokio_command("sh");
    command.args([
        "-c",
        r#"echo '{"content":[{"type":"text","text":"thread not found"}],"isError":true}'; echo warn >&2"#,
    ]);
    let error = format!("{:#}", wake_relay::run(command, None).await.unwrap_err());
    assert!(error.contains("thread not found"), "{error}");
    assert!(error.contains("warn"), "{error}");
}

#[test]
fn only_the_current_full_access_thread_can_use_configured_bypass() {
    let mut reply = json!({"structuredContent":{
        "threadId":"here", "runtimeMode":"full-access", "interactionMode":"default"
    }});
    assert!(wake_relay::grants_full_access("here", &reply));
    assert!(!wake_relay::grants_full_access("other", &reply));
    assert!(!wake_relay::grants_full_access("here", &Value::Null));
    reply["isError"] = json!(true);
    assert!(!wake_relay::grants_full_access("here", &reply));
    reply["isError"] = json!(false);
    reply["structuredContent"]["interactionMode"] = json!("plan");
    assert!(!wake_relay::grants_full_access("here", &reply));
    reply["structuredContent"]["interactionMode"] = json!("default");
    for mode in ["auto", "auto-accept-edits", "approval-required", "unknown"] {
        reply["structuredContent"]["runtimeMode"] = json!(mode);
        assert!(!wake_relay::grants_full_access("here", &reply));
    }
    // `t3 thread show --json`, for a thread with no run open.
    let mut shown = json!({"thread":{
        "threadId":"here", "runtimeMode":"full-access", "interactionMode":"default"
    }, "messages":[]});
    assert!(wake_relay::grants_full_access("here", &shown));
    assert!(!wake_relay::grants_full_access("other", &shown));
    shown["thread"]["runtimeMode"] = json!("approval-required");
    assert!(!wake_relay::grants_full_access("here", &shown));
}

#[tokio::test]
async fn a_held_turn_still_gets_its_full_access_check_answered() {
    let (_runtime, session, mut daemon, mut write, _output, mut thread) = hosted(true).await;
    emit(&mut write, turn_started()).await;
    posted(&mut thread).await;
    let request_id = "full-access-1".to_string();
    emit(&mut write, ServerEvent::FullAccessCheck { request_id }).await;
    // The answer itself depends on the T3 thread the tests run in, if any.
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(10), daemon.read_line(&mut line))
        .await
        .expect("the check was held with the turn")
        .unwrap();
    assert!(matches!(
        serde_json::from_str(&line).unwrap(),
        Request::ToolApprovalResponse { request_id, defer: false, .. } if request_id == "full-access-1"
    ));
    assert!(session.wake.lock().unwrap().is_some());
}
