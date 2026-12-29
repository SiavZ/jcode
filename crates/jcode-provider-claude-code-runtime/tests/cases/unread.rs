// Purpose: Write into a turn whose CLI no longer reads: a message of the user, or the result of a jcode tool.
// Invariants: Every such write ends, at a Stop or at its limit, and the CLI goes with the half line. The next prompt runs.
use super::*;
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};

/// No launch reached the first write. A daemon restart must preserve the
/// unread group, even when there was no older unread marker to claim.
#[tokio::test]
async fn fresh_unread_group_survives_startup_timeouts_and_restart() {
    let fake = Fake::new();
    let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
    let session = format!("timeout-{}", uuid::Uuid::new_v4());
    let provider = fake.provider();
    provider.bind_session(&session);
    let (mut messages, hint) = idle(&fake, &provider).await;
    messages.extend([
        Message::user("echo-prompt"),
        Message::user("delegate ended"),
    ]);
    let failed = late_turn(&fake, &provider, &messages, None, ALL).await;
    assert_eq!(errors(&failed), [(LATE.to_string(), None)]);
    provider.shutdown().await;
    assert_eq!(replay::sent(&fake), ["text"]);

    let provider = fake.provider();
    provider.bind_session(&session);
    messages.push(Message::user("another ended"));
    let answer = rewind::collect_with_hint(&provider, &messages, Some(&hint)).await;
    messages.extend([
        Message::assistant_text(&text(&answer)),
        Message::user("session"),
    ]);
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    assert_eq!(
        replay::sent(&fake),
        [
            "text",
            "echo-prompt\n\ndelegate ended\n\nanother ended",
            "session"
        ]
    );
}

/// A replacement account has no resume hint. An edited branch can still
/// end in adjacent user rows. Never reconstruct the rejected claim from them.
#[tokio::test]
async fn rejected_unread_proof_cannot_replay_adjacent_input_after_restart() {
    let fake = Fake::new();
    let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
    let session = format!("changed-{}", uuid::Uuid::new_v4());
    let provider = fake.provider();
    provider.bind_session(&session);
    let (mut messages, _) = idle(&fake, &provider).await;
    messages.push(Message::user("unread"));
    let failed = late_turn(&fake, &provider, &messages, None, ALL).await;
    assert_eq!(errors(&failed), [(LATE.to_string(), None)]);
    provider.shutdown().await;

    let provider = fake.provider();
    provider.bind_session(&session);
    messages.pop();
    messages.extend([Message::user("changed"), Message::user("echo-prompt")]);
    let events = run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    assert!(events.iter().any(|e| matches!(e,
        StreamEvent::StatusDetail { detail } if detail.contains("Please resend"))));
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2);
    replay::assert_only_input(&sent[1], "echo-prompt", "changed");
}

/// More than any pipe holds.
const LONG: usize = 300_000;

/// A session with one answered prompt, then `prompt`, and a queue that holds a
/// long message for that turn when `steered`.
async fn deaf(prompt: &str, steered: bool) -> (Fake, ClaudeCodeProvider, Vec<Message>) {
    let fake = Fake::new();
    let provider = fake.provider();
    let first = run_turn(&provider, &[Message::user("text")], None).await;
    let answered = Message::assistant_text(&text(&first));
    let queue = SoftInterruptQueue::default();
    if steered {
        queue.lock().unwrap().push(SoftInterruptMessage {
            content: "y".repeat(LONG),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::User,
            client_id: Some("id-long".into()),
        });
    }
    provider.set_soft_interrupt_queue(queue);
    let messages = vec![Message::user("text"), answered, Message::user(prompt)];
    (fake, provider, messages)
}

/// The next prompt is answered by the resumed session. Nothing of the message
/// the CLI did not read was run.
async fn goes_on(fake: &Fake, provider: &ClaudeCodeProvider, mut messages: Vec<Message>) {
    provider.set_soft_interrupt_queue(SoftInterruptQueue::default());
    messages.push(Message::user("session"));
    let events = run_turn(provider, &messages, None).await;
    assert!(text(&events).starts_with("session:resume:"), "{events:?}");
    assert_eq!(left_running(&pids(fake, "hung")).await, [""; 0]);
    let sent = replay::sent(fake);
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent.iter().all(|prompt| !prompt.contains("yyyy")));
    provider.shutdown().await;
}

/// The user presses Stop while the write hangs.
#[tokio::test]
async fn a_stop_ends_a_write_the_cli_does_not_read() {
    for prompt in ["deaf", "deaf asks"] {
        let (fake, provider, messages) = deaf(prompt, prompt == "deaf").await;
        let tools = tools();
        let turn = provider.complete(&messages, &tools, SYSTEM, None);
        let mut turn = turn.await.unwrap();
        if prompt == "deaf asks" {
            let request_id = loop {
                let event = turn.next().await.expect("a tool call").unwrap();
                if let StreamEvent::NativeToolCall { request_id, .. } = event {
                    break request_id;
                }
            };
            let result = NativeToolResult::error(request_id, "y".repeat(LONG));
            let results = provider.native_result_sender().unwrap();
            results.send(result).await.unwrap();
        }
        hung(&fake, 1).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        drop(turn);
        goes_on(&fake, &provider, messages).await;
    }
}

/// Nobody presses Stop. The turn ends at the limit and says why.
#[tokio::test]
async fn a_write_the_cli_does_not_read_ends_at_the_limit() {
    let (fake, provider, messages) = deaf("deaf", true).await;
    let events = past_the_limit(&fake, &provider, &messages).await;
    let errors = errors(&events);
    assert_eq!(errors.len(), 1, "{events:?}");
    assert!(errors[0].0.contains("stopped reading"), "{errors:?}");
    goes_on(&fake, &provider, messages).await;
}

#[tokio::test]
async fn started_input_is_history_on_cold_start_without_resume_hint() {
    let fake = Fake::new();
    let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
    let session = format!("started-{}", uuid::Uuid::new_v4());
    let provider = fake.provider();
    provider.bind_session(&session);
    let mut messages = vec![Message::user(&format!("blind {}", "x".repeat(30000)))];
    let failed = run_turn(&provider, &messages, None).await;
    assert!(!errors(&failed).is_empty());
    provider.shutdown().await;
    let provider = fake.provider();
    provider.bind_session(&session);
    messages.push(Message::user("echo-prompt"));
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    assert_eq!(pids(&fake, "effects").len(), 1);
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1]
            .rsplit("</previous_conversation>")
            .next()
            .unwrap()
            .trim(),
        "echo-prompt"
    );
}

#[tokio::test]
async fn rejected_input_stays_excluded_through_second_failure_and_restart() {
    let fake = Fake::new();
    let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
    let session = format!("twice-{}", uuid::Uuid::new_v4());
    let provider = fake.provider();
    provider.bind_session(&session);
    let (mut messages, hint) = idle(&fake, &provider).await;
    messages.push(Message::user("FIRST"));
    let failed = late_turn(&fake, &provider, &messages, None, ALL).await;
    assert_eq!(errors(&failed), [(LATE.to_string(), None)]);
    provider.shutdown().await;
    std::fs::remove_file(fake.root.join("hung")).unwrap();
    messages.pop();
    messages.extend([Message::user("changed"), Message::user("SECOND")]);
    let provider = fake.provider();
    provider.bind_session(&session);
    let failed = late_turn(&fake, &provider, &messages, Some(&hint), ALL).await;
    assert_eq!(errors(&failed), [(LATE.to_string(), None)]);
    assert!(
        failed.iter().any(
            |e| matches!(e, StreamEvent::StatusDetail { detail } if detail.contains("resend"))
        )
    );
    provider.shutdown().await;
    let provider = fake.provider();
    provider.bind_session(&session);
    messages.push(Message::user("echo-prompt"));
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    let sent = replay::sent(&fake);
    assert_eq!(sent.len(), 2);
    replay::assert_only_input(&sent[1], "SECOND\n\necho-prompt", "changed");
}
