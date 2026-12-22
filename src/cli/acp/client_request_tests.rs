//! Purpose: Exercise agent-to-client requests (ask_user forms and permission prompts) and a fork beside the idle reader.
//! Invariants: Fixtures use private streams; no daemon, provider or client process runs.
//! Outbound module/file tree:
//! src/cli/acp/client_request_tests.rs
//! └── src/cli/acp/client_feature_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/client_request_tests.rs
//! └── src/cli/acp/client_feature_tests.rs
use super::*;

fn approval(n: u32) -> ServerEvent {
    ServerEvent::ToolApproval {
        request_id: format!("r{n}"),
        tool_call_id: format!("toolu_{n}"),
        tool_name: "write".into(),
        input: json!({"file_path": "/work/notes.md", "content": "x"}),
    }
}

fn ask_user() -> ServerEvent {
    ServerEvent::AskUser {
        request_id: "ask-1".into(),
        tool_call_id: "toolu_ask".into(),
        questions: questions(),
    }
}

/// Marks `session` as running prompt turn `id`, whose approvals it answers.
fn drive_turn(session: &DaemonSession, id: u64) {
    session.prompt_running.store(true, Ordering::SeqCst);
    session.begin_own_turn(id);
}

/// The approval the prompt loop would forward for daemon request `r{n}`.
fn approve_in_turn(runtime: &AcpRuntime, session: &Arc<DaemonSession>, n: u32) {
    runtime.answer_tool_approval(
        Arc::clone(session),
        format!("r{n}"),
        format!("toolu_{n}"),
        "write".into(),
        json!({"file_path": "/work/notes.md", "content": "x"}),
    );
}

/// Back between turns, where the idle reader runs.
fn end_turn(session: &DaemonSession) {
    session.end_own_turn();
    session.prompt_running.store(false, Ordering::SeqCst);
}

/// Starts an idle-read session that asks one question and one permission, and
/// returns the two client requests (elicitation first).
async fn open_two_requests() -> (
    AcpRuntime,
    Arc<DaemonSession>,
    BufReader<ReadHalf>,
    WriteHalf,
    BufReader<tokio::io::DuplexStream>,
    Value,
    Value,
) {
    let (runtime, session, daemon, mut output) = fixture();
    runtime
        .client
        .observe_initialize(&json!({"clientCapabilities":{"elicitation":{"form":{}}}}));
    attach(&runtime, &session).await;
    runtime.spawn_idle_events(Arc::clone(&session));
    let (read, mut write) = daemon.into_split();
    emit(&mut write, ask_user()).await;
    let elicitation = next_json(&mut output).await;
    // Only a turn this client drives asks it to approve.
    drive_turn(&session, 1);
    approve_in_turn(&runtime, &session, 1);
    let permission = next_json(&mut output).await;
    end_turn(&session);
    (
        runtime,
        session,
        BufReader::new(read),
        write,
        output,
        elicitation,
        permission,
    )
}

/// The daemon answers in either order; returns (ask_user answers, approval allow).
async fn two_answers(
    read: &mut BufReader<ReadHalf>,
) -> (Option<Vec<crate::protocol::AskUserAnswer>>, bool) {
    let (mut answers, mut allow) = (None, None);
    for _ in 0..2 {
        match next_request(read).await {
            Request::AskUserResponse {
                request_id,
                answers: got,
                ..
            } => {
                assert_eq!(request_id, "ask-1");
                answers = Some(got);
            }
            Request::ToolApprovalResponse {
                request_id,
                allow: got,
                ..
            } => {
                assert_eq!(request_id, "r1");
                allow = Some(got);
            }
            other => panic!("unexpected daemon request {other:?}"),
        }
    }
    (answers.unwrap(), allow.unwrap())
}

#[tokio::test]
async fn ask_user_and_permissions_share_one_request_sequence() {
    let (runtime, _session, mut read, _write, _output, elicitation, permission) =
        open_two_requests().await;
    assert_eq!(elicitation["method"], "elicitation/create");
    assert_eq!(permission["method"], "session/request_permission");
    // One counter from 1, so the ids never collide.
    assert_eq!(
        (&elicitation["id"], &permission["id"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(permission["params"]["toolCall"]["toolCallId"], "toolu_1");
    let allow = json!({"jsonrpc":"2.0","id":2,"result":{"outcome":{"outcome":"selected","optionId":"allow_once"}}});
    let accept =
        json!({"jsonrpc":"2.0","id":1,"result":{"action":"accept","content":{"q1":"Blue"}}});
    assert!(runtime.route_client_response(&allow.to_string()));
    assert!(runtime.route_client_response(&accept.to_string()));
    let (answers, allow) = two_answers(&mut read).await;
    assert_eq!(answers.unwrap()[0].answers, ["Blue"]);
    assert!(allow);
}

#[tokio::test]
async fn session_cancel_dismisses_and_rejects_open_requests() {
    let (runtime, _session, mut read, _write, _output, elicitation, _permission) =
        open_two_requests().await;
    runtime
        .handle_session_cancel(JsonRpcMessage {
            id: None,
            method: Some("session/cancel".into()),
            params: json!({"sessionId": "fixture"}),
        })
        .await
        .unwrap();
    // Between turns there is no daemon interrupt, so both get an explicit answer.
    assert_eq!(two_answers(&mut read).await, (None, false));
    // The client's late answer finds nothing waiting and is dropped.
    let late = json!({"jsonrpc":"2.0","id":elicitation["id"],"result":{"action":"accept","content":{"q1":"Red"}}});
    assert!(runtime.route_client_response(&late.to_string()));
}

#[tokio::test]
async fn cancelling_a_queued_prompt_answers_the_background_turns_requests() {
    let (runtime, session, mut read, _write, _output, _, _) = open_two_requests().await;
    drive_turn(&session, 7);
    session.prompt_queued.store(true, Ordering::SeqCst);
    runtime
        .handle_session_cancel(JsonRpcMessage {
            id: None,
            method: Some("session/cancel".into()),
            params: json!({"sessionId": "fixture"}),
        })
        .await
        .unwrap();
    // The queued prompt sends no daemon interrupt, so the background turn needs both replies.
    assert_eq!(two_answers(&mut read).await, (None, false));
}

#[tokio::test]
async fn disconnect_dismisses_and_rejects_open_and_later_requests() {
    let (runtime, _session, mut read, mut write, mut output, _elicitation, _permission) =
        open_two_requests().await;
    runtime.client.disconnect();
    assert_eq!(two_answers(&mut read).await, (None, false));
    // A request after the disconnect is answered without asking anyone.
    emit(&mut write, approval(2)).await;
    let Request::ToolApprovalResponse {
        request_id, allow, ..
    } = next_request(&mut read).await
    else {
        panic!("expected an answer");
    };
    assert_eq!((request_id.as_str(), allow), ("r2", false));
    let nothing = tokio::time::timeout(Duration::from_millis(200), next_json(&mut output)).await;
    assert!(nothing.is_err(), "nothing is written to a gone client");
}

#[tokio::test]
async fn fork_gets_the_split_reply_while_the_source_idle_reader_runs() {
    let (runtime, session, daemon, mut output) = fixture();
    attach(&runtime, &session).await;
    runtime.spawn_idle_events(Arc::clone(&session));
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    emit(
        &mut write,
        ServerEvent::TextDelta {
            text: "idle".into(),
        },
    )
    .await;
    assert_eq!(
        next_json(&mut output).await["params"]["update"]["content"]["text"],
        "idle"
    );
    let source = Arc::clone(&session);
    let split = tokio::spawn(async move { split_session(&source).await });
    let Request::Split { id, .. } = next_request(&mut read).await else {
        panic!("expected a split request");
    };
    emit(
        &mut write,
        ServerEvent::SplitResponse {
            id,
            new_session_id: "session_child".into(),
            new_session_name: "child".into(),
        },
    )
    .await;
    assert_eq!(split.await.unwrap().unwrap(), "session_child");
}

/// The daemon's answer to approval `r{n}`: (allow, defer).
async fn approval_answer(read: &mut BufReader<ReadHalf>, n: u32) -> (bool, bool) {
    let Request::ToolApprovalResponse {
        request_id,
        allow,
        defer,
        ..
    } = next_request(read).await
    else {
        panic!("expected an approval answer");
    };
    assert_eq!(request_id, format!("r{n}"));
    (allow, defer)
}

#[tokio::test]
async fn approvals_of_turns_this_client_is_not_driving_defer_without_asking() {
    let (runtime, session, daemon, mut output) = fixture();
    attach(&runtime, &session).await;
    runtime.spawn_idle_events(Arc::clone(&session));
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    // Between our prompts: a peer wake, a schedule or another client's turn.
    emit(&mut write, approval(1)).await;
    assert_eq!(approval_answer(&mut read, 1).await, (false, true));
    // Our prompt waits behind another turn, whose approvals are not ours.
    drive_turn(&session, 7);
    session.prompt_queued.store(true, Ordering::SeqCst);
    approve_in_turn(&runtime, &session, 2);
    assert_eq!(approval_answer(&mut read, 2).await, (false, true));
    let nothing = tokio::time::timeout(Duration::from_millis(200), next_json(&mut output)).await;
    assert!(nothing.is_err(), "the client is never asked");
}

#[tokio::test]
async fn a_failed_permission_handler_defers_instead_of_rejecting() {
    let (runtime, session, daemon, mut output) = fixture();
    attach(&runtime, &session).await;
    drive_turn(&session, 1);
    let mut read = BufReader::new(daemon.into_split().0);
    approve_in_turn(&runtime, &session, 1);
    let request = next_json(&mut output).await;
    assert_eq!(request["method"], "session/request_permission");
    let failed = json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32603,
        "message":"ACP request handler failed for method 'session/request_permission'"}});
    assert!(runtime.route_client_response(&failed.to_string()));
    assert_eq!(approval_answer(&mut read, 1).await, (false, true));
    // A real rejection is still a rejection.
    approve_in_turn(&runtime, &session, 2);
    let request = next_json(&mut output).await;
    let reject = json!({"jsonrpc":"2.0","id":request["id"],
        "result":{"outcome":{"outcome":"selected","optionId":"reject_once"}}});
    assert!(runtime.route_client_response(&reject.to_string()));
    assert_eq!(approval_answer(&mut read, 2).await, (false, false));
}

#[tokio::test]
async fn a_failed_permission_request_in_t3s_own_turn_is_rejected_not_deferred() {
    let (runtime, session, daemon, mut output) = fixture();
    runtime
        .jcode_ext
        .set(vec!["background_tasks".to_string()])
        .unwrap();
    attach(&runtime, &session).await;
    drive_turn(&session, 1);
    let mut read = BufReader::new(daemon.into_split().0);
    approve_in_turn(&runtime, &session, 1);
    let request = next_json(&mut output).await;
    assert_eq!(request["method"], "session/request_permission");
    let failed = json!({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32603,
        "message":"ACP request handler failed for method 'session/request_permission'"}});
    assert!(runtime.route_client_response(&failed.to_string()));
    assert_eq!(approval_answer(&mut read, 1).await, (false, false));
}
