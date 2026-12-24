// Purpose: Check that turns started by another client keep their own approvals.
// Invariants: T3 is never asked about a turn it does not own.
// Outbound module/file tree:
// src/cli/acp/wake_relay_tests/peer_turns.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: tokio [test]
// └── src/cli/acp/wake_relay_tests.rs
use super::*;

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
