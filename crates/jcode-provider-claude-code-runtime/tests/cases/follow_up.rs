// Purpose: Drive wake adoption, child loss, mixed prompts and cancellation through the fake CLI.
// Invariants: Observe only the bound session and never send a provider wake as a user prompt.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/follow_up.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

pub(super) async fn run_two_prompts(provider: &ClaudeCodeProvider) {
    let events = run_turn(provider, &[Message::user("text please")], None).await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::SessionId(_)))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::TokenUsage { .. }))
    );
    assert!(errors(&events).is_empty(), "{events:?}");

    let limits = provider.rate_limit_snapshot().expect("rate limits stored");
    assert_eq!(limits.five_hour.unwrap().utilization, Some(0.25));
    // The same report reaches the daemon's account-usage list.
    assert!(
        jcode_provider_core::cli_usage::cli_account_usage()
            .iter()
            .any(|u| u.label.starts_with("Claude Code") && !u.windows.is_empty())
    );

    // Second turn goes to the same child: still one launch.
    let events = run_turn(
        provider,
        &[
            Message::user("text please"),
            Message::assistant_text("Hello from fake claude"),
            Message::user("text again"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
}

pub(super) async fn assert_task_lifecycle(provider: &ClaudeCodeProvider, session: &str) {
    use jcode_base::bus::{BackgroundTaskStatus, Bus, BusEvent};
    let mut bus = Bus::global().subscribe();

    let events = run_turn(provider, &[Message::user("bgtask")], None).await;
    assert_eq!(text(&events), "started");

    // The finish arrives after the turn ended; it must still reach the bus.
    let mut started = None;
    let mut finished = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while finished.is_none() {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("background task finish published after the turn")
            .unwrap();
        match event {
            BusEvent::UiActivity(a) if a.session_id.as_deref() == Some(session) => {
                started = Some(a.message)
            }
            BusEvent::BackgroundTaskCompleted(c) if c.session_id == session => finished = Some(c),
            _ => {}
        }
    }
    assert_eq!(
        started.as_deref(),
        Some("**Background task started** `bgfake1` · `subagent: Fake background agent`")
    );
    let finished = finished.unwrap();
    assert_eq!(finished.task_id, "bgfake1");
    assert!(matches!(finished.status, BackgroundTaskStatus::Completed));
    assert_eq!(
        finished.output_preview,
        "Agent \"Fake background agent\" completed"
    );
}

pub(super) async fn drain_stale_wake(provider: &ClaudeCodeProvider, wake: &str) {
    // A prompt runs first and shows the held turn.
    let history = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("text"),
    ];
    let events = run_turn(provider, &history, None).await;
    let shown = text(&events);
    assert!(shown.contains("continued"), "{events:?}");
    // jcode drops it now instead of running a turn for it.
    assert!(provider.is_stale_wake(wake));
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("text"),
        Message::assistant_text(&shown),
        Message::user(wake),
    ];
    let events = run_turn(provider, &messages, None).await;
    assert!(ended(&events), "{events:?}");
    assert!(text(&events).is_empty(), "{events:?}");
    // Final as it is: jcode must not retry it as a failed empty response.
    assert!(
        events.iter().any(
            |e| matches!(e, StreamEvent::MessageEnd { stop_reason: Some(r) }
            if r == jcode_message_types::NO_REPLY_STOP_REASON)
        ),
        "{events:?}"
    );
}

pub(super) async fn wake_from_an_exited_child(forget_session: bool) {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = format!("session-fake-exit-{forget_session}");
    let wake = wake_after(&provider, &session, "selfexit").await;
    // Let the child exit before the wake is handled.
    tokio::time::sleep(Duration::from_millis(800)).await;
    if forget_session {
        std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
    }
    let messages = [
        Message::user("selfexit"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    assert!(!provider.is_stale_wake(&wake), "the loss is still reported");
    let events = run_turn(&provider, &messages, None).await;
    let errors = errors(&events);
    let prompts: Vec<String> = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| row["message"].to_string())
        .collect();
    assert!(
        prompts.iter().all(|prompt| !prompt.contains("wake")),
        "the wake is never sent: {prompts:?}"
    );
    if forget_session {
        // The new session never saw the follow-up: it gets the conversation
        // and is asked to check the state before it goes on.
        assert!(errors.is_empty(), "{events:?}");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert!(prompts[1].contains("User: selfexit"), "{prompts:?}");
        assert!(prompts[1].contains("not a new request from the user"));
        assert!(text(&events).contains("unknown command This"), "{events:?}");
    } else {
        assert!(errors.is_empty(), "{events:?}");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert!(prompts[1].contains("A background task you started has finished"));
        assert!(text(&events).contains("unknown command A"), "{events:?}");
    }
    provider.shutdown().await;
}

pub(super) async fn lost_beside_prompt(
    provider: &ClaudeCodeProvider,
    wake: &str,
) -> Vec<StreamEvent> {
    // Let the child exit before the wake is handled.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let messages = [
        Message::user("selfexit"),
        Message::assistant_text("started"),
        Message::user(wake),
        Message::user("text"),
    ];
    run_turn(provider, &messages, None).await
}

pub(super) async fn change_effort(
    provider: &ClaudeCodeProvider,
    wake: &str,
    fake: &Fake,
) -> Vec<StreamEvent> {
    provider.set_reasoning_effort("high").unwrap();
    let messages = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(wake),
    ];
    let events = run_turn(provider, &messages, None).await;
    let shown = text(&events);
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(shown.starts_with("continued"), "{events:?}");
    assert_eq!(fake.launches().len(), 1, "the follow-up's child is kept");
    let next = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(wake),
        Message::assistant_text(&shown),
        Message::user("text"),
    ];
    run_turn(provider, &next, None).await
}

pub(super) async fn mixed_prompts(
    provider: &ClaudeCodeProvider,
    wake: &str,
    fake: &Fake,
) -> Vec<String> {
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(wake),
        Message::user("text"),
    ];
    let events = run_turn(provider, &messages, None).await;
    assert!(text(&events).contains("continued"), "{events:?}");
    sent_prompts(fake)
}

pub(super) async fn unseen_exchange(
    provider: &ClaudeCodeProvider,
    wake: &str,
    fake: &Fake,
) -> Vec<String> {
    let mut messages = vec![
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("asked elsewhere"),
        Message::assistant_text("answered elsewhere"),
        Message::user(wake),
    ];
    // Twice: the wake stays unseen, so it is still recognized.
    for _ in 0..2 {
        let events = run_turn(provider, &messages, None).await;
        assert!(ended(&events), "{events:?}");
        assert!(text(&events).is_empty(), "{events:?}");
    }
    messages.push(Message::user("text"));
    let events = run_turn(provider, &messages, None).await;
    assert!(
        text(&events).contains("continued"),
        "held output is shown: {events:?}"
    );
    sent_prompts(fake)
}

pub(super) async fn adopt(
    provider: &ClaudeCodeProvider,
    session: &str,
    command: &str,
    check_initial: impl FnOnce(&[StreamEvent]),
) -> Vec<StreamEvent> {
    use jcode_base::bus::{Bus, BusEvent};
    provider.bind_session(session);
    let mut bus = Bus::global().subscribe();

    let events = run_turn(provider, &[Message::user(command)], None).await;
    check_initial(&events);

    // Claude Code starts its own turn after ours ended; jcode is asked to wake.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let wake = loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("self-started turn wakes the session")
            .unwrap();
        if let BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == session
        {
            break event.message;
        }
    };

    // The woken turn shows that turn and answers its held tool request,
    // without sending the wake to Claude Code as a prompt.
    let messages = [
        Message::user(command),
        Message::assistant_text(&text(&events)),
        Message::user(&wake),
    ];
    run_turn(provider, &messages, None).await
}

pub(super) async fn cancel_queued_prompt(provider: &ClaudeCodeProvider) -> Vec<StreamEvent> {
    let mut stream = provider
        .complete(&[Message::user("queuedcancel")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Cancel once the CLI's own turn is showing, like Esc does.
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = stream.next().await {
            if matches!(event, Ok(StreamEvent::TextDelta(ref t)) if t.contains("follow-up")) {
                break;
            }
        }
    })
    .await
    .unwrap();
    drop(stream);
    let messages = [
        Message::user("queuedcancel"),
        Message::assistant_text("follow-up"),
        Message::user("text"),
    ];
    run_turn(provider, &messages, None).await
}
pub(super) async fn queued_exit(provider: &ClaudeCodeProvider, fake: &Fake) -> Vec<StreamEvent> {
    let mut messages = vec![
        Message::user("text"),
        Message::assistant_text("Hello from fake claude"),
        Message::user("queuedexit"),
    ];
    let events = run_turn(provider, &messages, None).await;
    assert!(text(&events).contains("follow-up"), "{events:?}");
    replay::assert_unread(&events);
    assert_eq!(replay::sent(fake), ["text", "queuedexit", "queuedexit"]);
    replay::play(fake, "queuedexit", "echo-prompt");
    messages.push(Message::assistant_text("follow-up"));
    messages.push(Message::user("echo-prompt"));
    run_turn(provider, &messages, None).await
}

pub(super) async fn unseen_attachment(
    provider: &ClaudeCodeProvider,
    wake: &str,
) -> Vec<StreamEvent> {
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user_with_images("", vec![("image/png".into(), "aGk=".into())]),
        Message::tool_result("toolu_x", "", false),
        Message::user(wake),
    ];
    run_turn(provider, &messages, None).await
}

pub(super) async fn unbind_approver(provider: &ClaudeCodeProvider) -> (Vec<StreamEvent>, String) {
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        approver: Some(std::sync::Arc::new(|_, _, _| {
            Box::pin(async { Some(false) })
        })),
        ..Default::default()
    });
    let wake = wake_after(provider, "session-fake-unbound", "selfturn").await;
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding::default());
    let messages = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(provider, &messages, None).await;
    let shown = text(&events);
    (events, shown)
}

pub(super) async fn pending_tool_reply(fake: &Fake) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let reply = fake
            .inputs()
            .into_iter()
            .find(|row| row["message"]["response"]["response"]["mcp_response"]["id"] == 7);
        if let Some(reply) = reply {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "open call answered");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(super) async fn adopt_wake(
    provider: &ClaudeCodeProvider,
    wake: &str,
    command: &str,
) -> Vec<StreamEvent> {
    let messages = [
        Message::user(command),
        Message::assistant_text("started"),
        Message::user(wake),
    ];
    run_turn(provider, &messages, None).await
}

/// Every prompt the fake CLI read, as JSON text.
pub(super) fn sent_prompts(fake: &Fake) -> Vec<String> {
    fake.inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| row["message"]["message"].to_string())
        .collect()
}

/// A wake alone, after the child that held its follow-up was replaced by a
/// new session: that session gets jcode's history and one request to check
/// the state and go on. Neither the wake nor an earlier prompt is sent again.
/// Returns the reply.
pub(super) async fn continued_in_a_new_session(
    fake: &Fake,
    provider: &ClaudeCodeProvider,
    messages: &[Message],
) -> String {
    let before = sent_prompts(fake).len();
    let events = run_turn(provider, messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(
        events.iter().any(|event| matches!(event,
            StreamEvent::StatusDetail { detail } if detail.contains("new session"))),
        "{events:?}"
    );
    // The fake runs the first word after the transcript: the request to
    // continue, not a prompt the old session already ran.
    assert!(text(&events).contains("unknown command This"), "{events:?}");
    let prompts = sent_prompts(fake);
    assert_eq!(prompts.len(), before + 1, "asked once: {prompts:?}");
    let sent = &prompts[before];
    assert!(sent.contains("<previous_conversation>"), "{sent}");
    assert!(sent.contains("not a new request from the user"), "{sent}");
    assert!(sent.contains("check the actual current state"), "{sent}");
    assert!(prompts.iter().all(|p| !p.contains("(wake ")), "{prompts:?}");
    let argv = fake.launches().last().unwrap()["argv"].to_string();
    assert!(!argv.contains("--resume"), "no old session resumed: {argv}");
    text(&events)
}

/// A setting changed while Claude Code held its own follow-up. A real prompt,
/// with or without the wake, goes to the resumed session with the new setting.
#[tokio::test]
async fn a_prompt_beside_a_held_follow_up_runs_with_the_changed_setting() {
    for (changed, prompt) in [("model", "model"), ("effort", "text"), ("system", "system")] {
        for with_wake in [true, false] {
            let fake = Fake::new();
            let provider = fake.provider();
            let session = format!("session-fake-changed-{changed}-{with_wake}");
            let wake = wake_after(&provider, &session, "selfdone").await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut system = SYSTEM;
            match changed {
                "model" => {
                    std::fs::write(fake.root.join("refuse-model"), "").unwrap();
                    provider.set_model("claude-code:claude-sonnet-5").unwrap();
                }
                "effort" => provider.set_reasoning_effort("high").unwrap(),
                _ => system = "You are jcode. NEWRULE",
            }
            let mut messages = vec![
                Message::user("selfdone"),
                Message::assistant_text("started"),
            ];
            messages.extend(with_wake.then(|| Message::user(&wake)));
            messages.push(Message::user(prompt));
            let events = run_turn_with_system(&provider, system, &messages, None).await;
            let case = format!("{changed}, wake {with_wake}: {events:?}");
            let launches = fake.launches();
            assert_eq!(launches.len(), 2, "{case}");
            let argv = launches[1]["argv"].to_string();
            assert!(argv.contains("--resume="), "{argv}");
            match changed {
                "model" => assert_eq!(text(&events), "model:claude-sonnet-5", "{case}"),
                "effort" => assert!(argv.contains("\"high\""), "{argv}"),
                _ => assert!(text(&events).contains("NEWRULE"), "{case}"),
            }
            assert_eq!(replay::sent(&fake), ["selfdone", prompt], "{case}");
            assert!(errors(&events).is_empty(), "{case}");
            let told = case.matches("restarted before its own follow-up").count();
            assert_eq!(told, usize::from(with_wake), "{case}");
            // Its own wake, still on the way, goes on with it later.
            assert_eq!(provider.is_stale_wake(&wake), with_wake, "{case}");
            provider.shutdown().await;
        }
    }
}

/// The wake alone only shows what the child holds, so a model change the CLI
/// refuses does not lose it. The next prompt gets the new model.
#[tokio::test]
async fn a_refused_model_change_still_shows_the_held_follow_up() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-refused-model", "selfdone").await;
    std::fs::write(fake.root.join("refuse-model"), "").unwrap();
    provider.set_model("claude-code:claude-sonnet-5").unwrap();
    let events = adopt_wake(&provider, &wake, "selfdone").await;
    assert_eq!(text(&events), "continued", "{events:?}");
    assert_eq!(fake.launches().len(), 1);
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
        Message::assistant_text("continued"),
        Message::user("model"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "model:claude-sonnet-5", "{events:?}");
    provider.shutdown().await;
}
