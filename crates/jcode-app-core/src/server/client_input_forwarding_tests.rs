// Purpose: Exercise pending input kinds when the receiving attachment closes.
// Invariants: Release each response waiter after disconnect without requiring a replacement client.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_input_forwarding_tests.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! release tool response waiters when their interactive attachment has closed.
use super::*;

async fn reject_after_disconnect<T>(
    request: crate::tool::ClientInputRequest,
    response: tokio::sync::oneshot::Receiver<T>,
) {
    let (requests, receiver) = mpsc::unbounded_channel();
    requests.send(request).unwrap();
    drop(requests);
    let (events, attachment) = mpsc::unbounded_channel();
    drop(attachment);
    let stdin = Arc::new(Mutex::new(HashMap::new()));
    let questions = Arc::new(Mutex::new(HashMap::new()));
    let approvals = Arc::new(Mutex::new(HashMap::new()));
    forward_client_input(
        receiver,
        events,
        Arc::clone(&stdin),
        Arc::clone(&questions),
        Arc::new(AtomicBool::new(true)),
        Arc::clone(&approvals),
    )
    .await;
    let response = tokio::time::timeout(std::time::Duration::from_secs(1), response)
        .await
        .expect("closed attachment must release the waiter immediately");
    assert!(response.is_err(), "closed attachment cannot answer");
    assert!(stdin.lock().await.is_empty());
    assert!(questions.lock().await.is_empty());
    assert!(approvals.lock().await.is_empty());
}

#[tokio::test]
async fn forwarding_releases_all_prompt_kinds_after_attachment_closes() {
    let (response_tx, response) = tokio::sync::oneshot::channel();
    reject_after_disconnect(
        crate::tool::ClientInputRequest::Stdin(crate::tool::StdinInputRequest {
            request_id: "stdin".into(),
            prompt: "Input".into(),
            is_password: false,
            response_tx,
        }),
        response,
    )
    .await;
    let (response_tx, response) = tokio::sync::oneshot::channel();
    reject_after_disconnect(
        crate::tool::ClientInputRequest::AskUser(crate::tool::AskUserInputRequest {
            request_id: "question".into(),
            tool_call_id: "call".into(),
            questions: Vec::new(),
            response_tx,
        }),
        response,
    )
    .await;
    let (response_tx, response) = tokio::sync::oneshot::channel();
    reject_after_disconnect(
        crate::tool::ClientInputRequest::ToolApproval(crate::tool::ToolApprovalInputRequest {
            request_id: "approval".into(),
            tool_call_id: "call".into(),
            tool_name: "bash".into(),
            input: serde_json::json!({}),
            response_tx,
        }),
        response,
    )
    .await;
    let (response_tx, response) = tokio::sync::oneshot::channel();
    reject_after_disconnect(
        crate::tool::ClientInputRequest::FullAccessCheck {
            request_id: "access".into(),
            response_tx,
        },
        response,
    )
    .await;
}

/// The client left before the forwarder reached its last questions.
#[tokio::test]
async fn questions_queued_for_a_leaving_client_are_answered_at_once() {
    let (requests, receiver) = mpsc::unbounded_channel();
    // The writer still runs for a moment and reads nothing more.
    let (events, _attachment) = mpsc::unbounded_channel();
    let approvals = Arc::new(Mutex::new(HashMap::new()));
    let mut forwarder = tokio::spawn(forward_client_input(
        receiver,
        events,
        Arc::default(),
        Arc::default(),
        Arc::default(),
        Arc::clone(&approvals),
    ));
    let mut answers = vec![];
    for n in 0..2 {
        let (response_tx, response) = tokio::sync::oneshot::channel();
        requests
            .send(crate::tool::ClientInputRequest::FullAccessCheck {
                request_id: format!("access-{n}"),
                response_tx,
            })
            .unwrap();
        answers.push(response);
    }
    stop_client_input(&mut forwarder, &approvals).await;
    for answer in answers {
        tokio::time::timeout(std::time::Duration::from_secs(1), answer)
            .await
            .expect("a question outlived the client it was for")
            .unwrap_err();
    }
}
