// Purpose: Check approvals that wait with a wake or cannot be shown.
// Invariants: An approval nobody answers is rejected.
// Outbound module/file tree:
// src/cli/acp/wake_relay_tests/held_approvals.rs
// ├── external: tokio [test]
// └── src/cli/acp/wake_relay_tests.rs
use super::*;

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
