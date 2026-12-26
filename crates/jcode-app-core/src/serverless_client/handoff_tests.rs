// Purpose: Test interleave acknowledgements, ambiguous responses and pre-submission failures.
// Invariants: Recognize only complete handoffs and restore unacknowledged human input.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/lookup_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/preflight_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/receipt_tests.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: uuid [test]
use super::*;
use crate::message::{Message, StreamEvent};
use crate::provider::Provider;
use futures::StreamExt;
use jcode_serverless::gateway::{
    CAPABILITIES_HEADER, CLIENT_ENV_HEADER, SUPERSEDE_STALE_TURN_HEADER, TURN_ID_HEADER,
};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[path = "preflight_tests.rs"]
mod preflight_tests;
#[path = "receipt_tests.rs"]
mod receipt_tests;

#[tokio::test(start_paused = true)]
async fn interleaves_wake_on_enqueue_without_a_timer_and_restore_unconfirmed_input() {
    use jcode_agent_runtime::{InterruptSignal, SoftInterruptQueue, SoftInterruptSource};
    let session = "interleave-signal";
    let queue = SoftInterruptQueue::default();
    let control = crate::server::SessionControlHandle::cancel_only(
        session,
        queue.clone(),
        InterruptSignal::new(),
    );
    let fwd = InterleaveForwarder::new(queue.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let client = build_client(&url, None).unwrap();
    assert!(control.queue_soft_interrupt(
        "other".into(),
        vec![],
        false,
        SoftInterruptSource::System
    ));
    {
        let run = fwd.run(&client, &url, session, "grant", "t");
        tokio::pin!(run);
        assert!(futures::poll!(&mut run).is_pending());
        crate::wait_registry::notify_user_input("not-this-turn");
        assert!(futures::poll!(&mut run).is_pending());
        assert!(control.queue_soft_interrupt_with_id(
            "course correction".into(),
            vec![("image/png".into(), "data".into())],
            false,
            SoftInterruptSource::User,
            Some("m1".into())
        ));
        assert!(futures::poll!(&mut run).is_pending());
        assert_eq!(control.pending_soft_interrupt_count(), 1);
        assert_eq!(fwd.sent.lock().unwrap()[0].content, "course correction");
        // Dropping the forwarder in the middle of the request must not lose
        // the message or reorder it behind a second unprocessed input.
        assert!(control.queue_soft_interrupt(
            "second".into(),
            vec![],
            false,
            SoftInterruptSource::User
        ));
    }
    fwd.restore_unconfirmed();
    let first = fwd.take_user_message().unwrap();
    assert_eq!(first.client_id.as_deref(), Some("m1"));
    assert_eq!(first.images[0].1, "data");
    assert_eq!(fwd.take_user_message().unwrap().content, "second");
    assert!(fwd.take_user_message().is_none());
    assert_eq!(queue.lock().unwrap()[0].content, "other");
}

#[test]
fn interleave_confirmation_never_consumes_human_input_for_machine_notices() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource as S};
    let fwd = InterleaveForwarder::new(Default::default());
    let text = crate::todo::SWARM_PARALLELISM_NUDGE_MESSAGE;
    for (source, id) in [
        (S::User, Some("first")),
        (S::User, None),
        (S::JarvisUser, None),
    ] {
        fwd.sent.lock().unwrap().push(SoftInterruptMessage {
            content: text.into(),
            images: vec![],
            urgent: false,
            source,
            client_id: id.map(str::to_owned),
        });
    }
    for role in ["system", "background_task", "file_activity"] {
        fwd.confirm(text, Some(role), &["first".into()]);
    }
    fwd.confirm(text, None, &[]);
    assert_eq!(fwd.sent.lock().unwrap().len(), 3);
    fwd.confirm(
        &format!("{text}\n\n{text}"),
        Some("user"),
        &["first".into()],
    );
    fwd.restore_unconfirmed();
    assert_eq!(fwd.take_user_message().unwrap().source, S::JarvisUser);
    assert!(fwd.take_user_message().is_none());
}

#[test]
fn only_unambiguous_terminal_200_can_authorize_resume() {
    let id = uuid::Uuid::new_v4().to_string();
    let token = json!({"handoff":id}).to_string();
    assert!(TurnOutcome::parse(StatusCode::ACCEPTED, &token).is_err());
    for body in [
        r#"{"handoff":"invalid"}"#.to_owned(),
        json!({"handoff":id,"response":"ambiguous"}).to_string(),
        format!(r#"{{"handoff":"{id}","handoff":"{id}"}}"#),
        r#"{"response":"first","response":"second"}"#.to_owned(),
        r#"{"response":"ok","served_model":"first","served_model":"second"}"#.to_owned(),
        r#"{"response":"ok","handoff":null}"#.to_owned(),
        r#"{"response":"ok","response_usage":{"input_tokens":1,"input_tokens":2}}"#.to_owned(),
        r#"{"response":"ok","response_usage":{"metered_cost_nanos":0}}"#.to_owned(),
        r#"{"response":"ok","response_usage":[1,2,null,null,true]}"#.to_owned(),
        json!({"handoff":id,"response_usage":{}}).to_string(),
        r#"["response",null]"#.to_owned(),
        "{}".to_owned(),
    ] {
        assert!(TurnOutcome::parse(StatusCode::OK, &body).is_err());
    }
}

async fn next_request(listener: &TcpListener) -> (BufReader<TcpStream>, String) {
    loop {
        let mut socket = BufReader::new(listener.accept().await.unwrap().0);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            if socket.read_line(&mut headers).await.unwrap_or_default() == 0 {
                break;
            }
        }
        if headers.starts_with("POST ") || headers.starts_with("GET /health ") {
            return (socket, headers);
        }
        // Progress polling races the response headers and may be abandoned.
        assert!(headers.is_empty() || headers.contains("/progress "));
    }
}

fn header<'a>(headers: &'a str, name: &str) -> &'a str {
    headers
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .unwrap()
        .1
}

async fn reply(socket: &mut BufReader<TcpStream>, mime: &str, body: &str) {
    socket.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
}

/// Read the full request before simulating loss. A second POST would hang
/// this test because only the first connection receives a response.
async fn after_submission(response: &[u8]) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let server = async {
        let (mut socket, headers) = next_request(&listener).await;
        assert!(headers.starts_with("POST /v1/sessions/delivery/turn "));
        assert!(!headers.contains(SUPERSEDE_STALE_TURN_HEADER));
        assert_eq!(
            header(&headers, CAPABILITIES_HEADER),
            "turns.v1,turns.recovery.v1"
        );
        let mut body = vec![0; header(&headers, "content-length").parse().unwrap()];
        socket.read_exact(&mut body).await.unwrap();
        socket.get_mut().write_all(response).await.unwrap();
    };
    // Only a hang guard: building the client can take seconds on a busy Mac.
    tokio::time::timeout(Duration::from_secs(180), async {
        let ((), result) = tokio::join!(
            server,
            send_turn(&gateway, "delivery", "grant", "anthropic", "hello")
        );
        result
    })
    .await
    .expect("unexpected second turn submission")
}

async fn sse(body: &str) -> Result<String> {
    after_submission(format!("HTTP/1.1 200 OK\r\nContent-Type: Text/Event-Stream; charset=utf-8\r\nConnection: close\r\n\r\n{body}").as_bytes()).await
}

fn assert_unknown(error: anyhow::Error) {
    assert!(
        error
            .to_string()
            .starts_with("hosted turn outcome unknown:"),
        "{error:#}"
    );
    assert!(!is_missing_vault_account(&error));
    assert!(
        crate::network_retry::classify_network_interruption(error.as_ref()).is_none(),
        "{error:#}"
    );
}

#[tokio::test]
async fn only_connection_failure_before_submission_is_recoverable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let error = send_turn(&gateway, "not-sent", "grant", "anthropic", "hello")
        .await
        .unwrap_err();
    assert!(error.to_string().starts_with("failed to connect to"));
    assert!(crate::network_retry::classify_network_interruption(error.as_ref()).is_some());

    for response in [
        b"".as_slice(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 512\r\n\r\n{\"response\":\"incomplete\"}",
        b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 512\r\n\r\nretry after 5 seconds",
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"response\":\"\xff\"}",
        b"HTTP/1.1 202 Accepted\r\nConnection: close\r\n\r\n{\"response\":\"pending\"}",
        b"HTTP/1.1 307 Temporary Redirect\r\nLocation: /duplicate\r\nContent-Length: 0\r\n\r\n",
    ] {
        assert_unknown(after_submission(response).await.unwrap_err());
    }
}

#[tokio::test]
async fn malformed_or_unterminated_sse_cannot_authorize_recovery() {
    let end = json!({"type":"end", "status":"200 OK", "body":r#"{"response":"done"}"#});
    assert_eq!(
        sse(&format!(": keepalive\r\n\r\ndata: {end}\r\n\r\n"))
            .await
            .unwrap(),
        "done"
    );
    for frame in [
        format!("data: {end}\n"),
        format!("data: {end}\ndata: {end}\n\n"),
        format!("data: {{broken\n\ndata: {end}\n\n"),
        "data: {\"type\":\"end\",\"status\":\"429 Too Many Requests\"}\n\n".into(),
        "data: {\"type\":\"end\",\"body\":\"connection reset by peer\"}\n\n".into(),
        "data: {\"type\":\"end\",\"status\":\"200 OK\",\"status\":\"429\",\"body\":\"rate limited\"}\n\n".into(),
        "data: {\"type\":\"end\",\"status\":\"+429\",\"body\":\"rate limited\"}\n\n".into(),
        "data: {\"type\":\"progress\",\"text\":\"hello\"}\n\n".into(),
    ] {
        assert_unknown(sse(&frame).await.unwrap_err());
    }
}

#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn late_vault_conflict_cannot_replay_earlier_tools() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let end = json!({"type":"end", "status":"409 Conflict", "body":"turn execution or persistence failed: selected serverless account is not in the uploaded vault"});
    let tool = json!({"type":"progress", "events":[{"kind":"tool_exec","id":"t"}]});
    assert_unknown(
        sse(&format!("data: {tool}\n\ndata: {end}\n\n"))
            .await
            .unwrap_err(),
    );
    for event in [json!({"kind":"tool_exec"}), json!({"kind":"future_action"})] {
        let unknown = json!({"type":"progress", "events":[event]});
        assert_unknown(
            sse(&format!("data: {unknown}\n\ndata: {end}\n\n"))
                .await
                .unwrap_err(),
        );
    }
    let setup = json!({"type":"progress", "events":[{"kind":"todos","payload":"{}"}]});
    assert!(is_missing_vault_account(
        &sse(&format!("data: {setup}\n\ndata: {end}\n\n"))
            .await
            .unwrap_err()
    ));
}

/// An older gateway runs tools and reports only the text around them.
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn a_limit_after_text_alone_is_not_sent_again() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let text = json!({"type":"progress", "text":"Ran it."});
    let end = json!({"type":"end", "status":"429 Too Many Requests",
        "body":"usage limit reached, resets in 3600 seconds"});
    assert_unknown(
        sse(&format!("data: {text}\n\ndata: {end}\n\n"))
            .await
            .unwrap_err(),
    );
}

#[test]
fn legacy_worker_loss_is_unsafe_even_before_visible_progress() {
    let (prompt, context) = conversation::prepare_turn(&[Message::user("hello")], "").unwrap();
    let mut request = TurnRequest {
        provider: "worker".into(),
        plan_title: None,
        prompt,
        context: Some(context),
    };
    let failure = |request: &TurnRequest, status, body: &str| {
        finish(request, status, body.into(), false).err().unwrap()
    };
    assert_unknown(failure(
        &request,
        StatusCode::BAD_GATEWAY,
        "turn execution or persistence failed: inference worker disconnected",
    ));
    let limited = "turn execution or persistence failed: 429 Too Many Requests";
    assert!(
        failure(&request, StatusCode::TOO_MANY_REQUESTS, limited)
            .to_string()
            .starts_with("turn failed (429")
    );
    request.context.as_mut().unwrap().worker_owns_loop = true;
    assert_unknown(failure(&request, StatusCode::TOO_MANY_REQUESTS, limited));
    let admission = failure(&request, StatusCode::TOO_MANY_REQUESTS, "too many turns");
    assert!(admission.to_string().starts_with("turn failed (429"));
}

#[tokio::test]
async fn standalone_turn_cannot_resume_even_on_a_valid_token() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = format!("http://{}", listener.local_addr().unwrap());
    let server = async {
        let (mut socket, headers) = next_request(&listener).await;
        assert!(!headers.contains("x-jcode-handoff"));
        reply(
            &mut socket,
            "application/json",
            &json!({"handoff":uuid::Uuid::new_v4().to_string()}).to_string(),
        )
        .await;
    };
    let ((), result) = tokio::join!(
        server,
        send_turn(&gateway, "standalone", "grant", "anthropic", "hello")
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("unsolicited handoff")
    );
}

#[path = "handoff/lookup_tests.rs"]
mod lookup;
#[path = "handoff/resume_tests.rs"]
mod resume;
#[path = "handoff/vault_tests.rs"]
mod vault;

async fn sever_stream(listener: &TcpListener, session: &str) -> String {
    let (mut socket, headers) = next_request(listener).await;
    assert!(headers.starts_with(&format!("POST /v1/sessions/{session}/turn ")));
    let id = header(&headers, TURN_ID_HEADER);
    let mut body = vec![0; header(&headers, "content-length").parse().unwrap()];
    socket.read_exact(&mut body).await.unwrap();
    socket.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Jcode-Turn-Result: v1\r\nContent-Length: 9999\r\n\r\ndata: {\"type\":\"progress\",\"text\":\"hel\"}\n\n").await.unwrap();
    id.to_owned()
}

async fn next_lookup(listener: &TcpListener, session: &str, id: &str) -> BufReader<TcpStream> {
    let turn = format!("GET /v1/sessions/{session}/turns/{id}");
    loop {
        let mut socket = BufReader::new(listener.accept().await.unwrap().0);
        let mut headers = String::new();
        // The POST response cancels its progress poll. It can leave a TCP
        // connection with no request, or a progress GET ahead of the lookup.
        if socket.read_line(&mut headers).await.unwrap() == 0 {
            continue;
        }
        while !headers.ends_with("\r\n\r\n") {
            assert!(socket.read_line(&mut headers).await.unwrap() > 0);
        }
        assert_eq!(header(&headers, GRANT_HEADER), "grant");
        if headers.starts_with(&format!("{turn}/progress ")) {
            continue;
        }
        assert!(headers.starts_with(&format!("{turn}/result ")));
        assert_eq!(header(&headers, SERVING_MODEL_HEADER), "1");
        assert_eq!(header(&headers, RESPONSE_USAGE_HEADER), "1");
        return socket;
    }
}
