//! Purpose: Provide the hosted fixture and check that a held turn is replayed by its wake prompt.
//! Invariants: Protocol fixtures use private streams. The T3 poster is a channel and starts nothing.
//! Outbound module/file tree:
//! src/cli/acp/wake_relay_tests.rs
//! ├── crates/jcode-base/src/protocol.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── external: anyhow [test]
//! ├── external: serde_json [test]
//! ├── external: tokio [test]
//! ├── src/cli/acp/mode_permission_tests.rs
//! ├── src/cli/acp/turn_signal_tests.rs
//! ├── src/cli/acp/wake_relay_tests/held_approvals.rs
//! └── src/cli/acp/wake_relay_tests/peer_turns.rs
use super::*;

#[path = "wake_relay_tests/held_approvals.rs"]
mod held_approvals;
#[path = "wake_relay_tests/peer_turns.rs"]
mod peer_turns;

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

#[path = "turn_signal_tests.rs"]
mod turn_signal_tests;
