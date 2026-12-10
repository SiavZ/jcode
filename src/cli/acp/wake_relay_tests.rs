//! Purpose: Verify that a turn the daemon starts between prompts is held for T3 and replayed by its wake prompt.
//! Invariants: Protocol fixtures use private streams; the T3 poster is a channel, nothing is spawned.
//! Outbound module/file tree:
//! src/cli/acp/wake_relay_tests.rs
//! └── src/cli/acp/mode_permission_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/wake_relay_tests.rs
//! └── src/cli/acp/mode_permission_tests.rs
use super::*;

fn turn_started() -> ServerEvent {
    ServerEvent::TurnStarted {
        identity: crate::protocol::TurnIdentity {
            runtime_generation: "runtime-test".into(),
            turn_id: 3,
        },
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

#[cfg(unix)]
#[tokio::test]
async fn a_failed_post_reports_the_mcp_reason() {
    let mut command = tokio::process::Command::new("sh");
    command.args([
        "-c",
        r#"echo '{"content":[{"type":"text","text":"thread not found"}],"isError":true}'; echo warn >&2"#,
    ]);
    let error = format!("{:#}", wake_relay::run(command, None).await.unwrap_err());
    assert!(error.contains("thread not found"), "{error}");
    assert!(error.contains("warn"), "{error}");
}
