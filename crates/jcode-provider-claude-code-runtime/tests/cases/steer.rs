// Purpose: Prove a message queued mid-turn reaches the running CLI once and is taken back when it cannot run.
// Invariants: Assert what the child read on stdin and what is left in jcode's queue, not only stream output.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/steer.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};
use jcode_provider_core::EventStream;

struct Turn {
    queue: SoftInterruptQueue,
    stream: EventStream,
    events: Vec<StreamEvent>,
}

impl Turn {
    async fn start(provider: &ClaudeCodeProvider, prompt: &str) -> Self {
        Self::start_with(provider, &[Message::user(prompt)]).await
    }

    async fn start_with(provider: &ClaudeCodeProvider, messages: &[Message]) -> Self {
        let queue = SoftInterruptQueue::default();
        provider.set_soft_interrupt_queue(queue.clone());
        let stream = provider
            .complete(messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        Self {
            queue,
            stream,
            events: Vec::new(),
        }
    }

    fn push(&self, content: &str, source: SoftInterruptSource) {
        self.queue.lock().unwrap().push(SoftInterruptMessage {
            content: content.into(),
            images: vec![("image/png".into(), "AAAA".into())],
            urgent: false,
            source,
            client_id: Some(format!("id-{content}")),
        });
    }

    fn queued(&self) -> Vec<String> {
        let queue = self.queue.lock().unwrap();
        queue.iter().map(|m| m.content.clone()).collect()
    }

    /// Collect events through the first match, or to the end of the stream.
    /// Takes a started steer off the queue, as the agent does.
    async fn read_until(&mut self, last: impl Fn(&StreamEvent) -> bool) {
        let read = async {
            while let Some(event) = self.stream.next().await {
                let event = event.unwrap();
                if let StreamEvent::SoftInterruptRelayed { client_ids, .. } = &event {
                    self.queue
                        .lock()
                        .unwrap()
                        .retain(|m| m.client_id.as_ref() != client_ids.first());
                }
                let done = last(&event);
                self.events.push(event);
                if done {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), read)
            .await
            .expect("the turn goes on");
    }

    fn at(&self, find: impl Fn(&StreamEvent) -> bool) -> usize {
        let hits: Vec<usize> = (0..self.events.len())
            .filter(|&i| find(&self.events[i]))
            .collect();
        assert_eq!(hits.len(), 1, "exactly once: {:?}", self.events);
        hits[0]
    }

    fn injected(&self) -> bool {
        self.events.iter().any(is_injection)
    }
}

fn is_injection(event: &StreamEvent) -> bool {
    matches!(event, StreamEvent::SoftInterruptRelayed { .. })
}

fn is_end(event: &StreamEvent) -> bool {
    matches!(event, StreamEvent::MessageEnd { .. })
}

fn is_text(event: &StreamEvent) -> bool {
    matches!(event, StreamEvent::TextDelta(_))
}

fn is_tool_start(event: &StreamEvent) -> bool {
    matches!(event, StreamEvent::ToolUseStart { .. })
}

/// Let the fake's tool `step` return.
fn finish_step(fake: &Fake, step: usize) {
    std::fs::write(fake.root.join(format!("step-{step}")), "").unwrap();
}

/// Wait until the child read a line that matches.
async fn child_read(fake: &Fake, find: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        // The last line may still be half written.
        let log = std::fs::read_to_string(fake.root.join("argv.log.stdin")).unwrap_or_default();
        let found = log
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .map(|row| row["message"].clone())
            .find(&find);
        if let Some(line) = found {
            return line;
        }
        assert!(tokio::time::Instant::now() < deadline, "not read: {log}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn says(line: &Value, text: &str) -> bool {
    line["type"] == "user" && line["message"]["content"].to_string().contains(text)
}

fn is_control(line: &Value, subtype: &str) -> bool {
    line["request"]["subtype"] == subtype
}

fn prompts(fake: &Fake) -> Vec<String> {
    fake.inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| {
            let content = row["message"]["message"]["content"].as_array().unwrap();
            content.last().unwrap()["text"].as_str().unwrap().into()
        })
        .collect()
}

#[tokio::test]
async fn steer_is_injected_at_the_next_tool_boundary() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut turn = Turn::start(&provider, "steps 3").await;
    finish_step(&fake, 1);
    turn.read_until(|e| matches!(e, StreamEvent::ToolResult { .. }))
        .await;
    turn.read_until(is_tool_start).await;
    turn.push("turn left", SoftInterruptSource::User);
    let line = child_read(&fake, |line| says(line, "turn left")).await;
    assert_eq!(line["message"]["content"][0]["type"], "image");
    assert_eq!(line["message"]["content"][1]["text"], "turn left");
    assert_eq!(turn.queued(), ["turn left"], "queued until it starts");

    finish_step(&fake, 2);
    turn.read_until(is_injection).await;
    assert!(turn.queued().is_empty());
    assert!(!ended(&turn.events), "reported while the reply still runs");
    finish_step(&fake, 3);
    turn.read_until(|_| false).await;

    let injected = turn.at(is_injection);
    let StreamEvent::SoftInterruptRelayed { client_ids, .. } = &turn.events[injected] else {
        unreachable!()
    };
    assert_eq!(client_ids, &["id-turn left"]);
    let result = turn.at(
        |e| matches!(e, StreamEvent::ToolResult { tool_use_id, .. } if tool_use_id == "toolu_step2"),
    );
    let reply = turn.at(|e| matches!(e, StreamEvent::TextDelta(t) if t == "steered:turn left"));
    assert!(result < injected && injected < reply, "{:?}", turn.events);
    assert!(reply < turn.at(is_end), "{:?}", turn.events);
    assert_eq!(prompts(&fake), ["steps 3", "turn left"]);
    provider.shutdown().await;
}

/// The CLI runs a steer left at the turn's end as its next command. The same
/// stream shows it, and the next prompt sends neither again.
#[tokio::test]
async fn steer_sent_after_the_last_tool_runs_in_the_same_turn() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut turn = Turn::start(&provider, "steps 0 late").await;
    turn.read_until(is_text).await;
    turn.push("one more", SoftInterruptSource::User);
    turn.read_until(|_| false).await;

    let injected = turn.at(is_injection);
    assert_eq!(turn.at(is_end), turn.events.len() - 1);
    assert_eq!(text(&turn.events[..injected]), "final");
    assert_eq!(text(&turn.events[injected..]), "\n\nran:one more");
    assert!(errors(&turn.events).is_empty(), "{:?}", turn.events);
    assert!(turn.queued().is_empty());

    let history = [
        Message::user("steps 0 late"),
        Message::assistant_text(&text(&turn.events[..injected])),
        Message::user("[2026-12-25T10:00:00.000Z] one more"),
        Message::assistant_text(&text(&turn.events[injected..])),
        Message::user("next"),
    ];
    let events = run_turn(&provider, &history, None).await;
    assert_eq!(text(&events), "ran:next");
    assert_eq!(prompts(&fake), ["steps 0 late", "one more", "next"]);
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

/// The usage limit cuts the steer's own run. The retry sends only the steer
/// again, and to the same session: jcode's history did not change.
#[tokio::test]
async fn steer_cut_by_a_usage_limit_is_retried_in_its_own_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let prompt = "steps 0 limited";
    let mut turn = Turn::start(&provider, prompt).await;
    turn.read_until(is_text).await;
    turn.push("one more", SoftInterruptSource::User);
    turn.read_until(|_| false).await;
    turn.at(is_injection);
    assert_eq!(errors(&turn.events).len(), 1, "{:?}", turn.events);
    assert!(turn.queued().is_empty());

    // jcode saved the reply before the steer and dropped the one after it.
    let history = [
        Message::user(prompt),
        Message::assistant_text("final"),
        Message::user("one more"),
    ];
    let events = run_turn(&provider, &history, None).await;
    assert_eq!(text(&events), "ran:one more");
    assert_eq!(prompts(&fake), [prompt, "one more", "one more"]);
    assert_eq!(fake.launches().len(), 1, "the same session goes on");
    provider.shutdown().await;
}

/// The request that stands in for a lost follow-up finished, and the steer sent
/// during its last words ran next, in full or into the usage limit. Either way
/// the follow-up was continued: the next account only gets the steer or the next
/// prompt, and no notice that nothing went on.
#[tokio::test]
async fn steer_after_a_continued_follow_up_leaves_it_finished() {
    for limited in [false, true] {
        let fake = Fake::new();
        let provider = replay::two_accounts(&fake);
        let mut history = vec![Message::user("selfdone")];
        let session = format!("session-fake-steered-continuation-{limited}");
        let (wake, _) = wake_and_turn(&provider, &session, &history).await;
        provider.reset_conversation_state().await.unwrap();
        history.extend([Message::assistant_text("started"), Message::user(&wake)]);
        let script = if limited {
            "steps 0 limited"
        } else {
            "steps 0 late"
        };
        replay::play(&fake, "This", script);
        let mut turn = Turn::start_with(&provider, &history).await;
        turn.read_until(is_text).await;
        turn.push("text please", SoftInterruptSource::User);
        turn.read_until(|_| false).await;
        let injected = turn.at(is_injection);
        assert_eq!(errors(&turn.events).len(), usize::from(limited));
        assert!(provider.is_stale_wake(&wake), "{limited}: answered");

        history.extend([
            Message::assistant_text(&text(&turn.events[..injected])),
            Message::user("text please"),
        ]);
        if !limited {
            history.extend([
                Message::assistant_text(&text(&turn.events[injected..])),
                Message::user("text"),
            ]);
        }
        replay::use_account(&provider, "b");
        let events = run_turn(&provider, &history, None).await;
        assert_eq!(text(&events), "Hello from fake claude", "{limited}");
        assert_eq!(replay::reported(&events), 0, "{limited}: {events:?}");
        let sent = prompts(&fake);
        let input = if limited { "text please" } else { "text" };
        replay::assert_only_input(sent.last().unwrap(), input, "selfdone");
        provider.shutdown().await;
    }
}

/// The CLI read a message the user sent during its own follow-up, and died. The
/// message may have been acted on, so the follow-up does not go on by itself.
/// The message stays in jcode's queue.
#[tokio::test]
async fn follow_up_that_dies_beside_a_steer_is_not_continued() {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = "session-fake-steered-exit";
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    let mut history = vec![Message::user("selfexit twice")];
    let (wake, _) = wake_and_turn(&provider, session, &history).await;
    assert_eq!(next_wake(&mut bus, session).await, wake);
    history.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &history, None).await;
    let second = next_wake(&mut bus, session).await;
    history.extend([
        Message::assistant_text(&text(&events)),
        Message::user(&second),
    ]);
    let mut turn = Turn::start_with(&provider, &history).await;
    turn.read_until(is_text).await;
    turn.push("steer", SoftInterruptSource::User);
    turn.read_until(|_| false).await;
    assert_eq!(text(&turn.events), "second", "{:?}", turn.events);
    assert_eq!(errors(&turn.events).len(), 1, "{:?}", turn.events);
    assert_eq!(turn.queued(), ["steer"]);
    assert_eq!(prompts(&fake), ["selfexit twice", "steer"]);
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

/// The effort changed, and the child stays only to show its follow-up. A message
/// the user sends meanwhile would run there with the old effort, so it is not
/// handed over.
#[tokio::test]
async fn steer_is_not_handed_to_a_child_with_outdated_settings() {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = "session-fake-steered-outdated";
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    let mut history = vec![Message::user("selfexit twice gated")];
    let (wake, _) = wake_and_turn(&provider, session, &history).await;
    assert_eq!(next_wake(&mut bus, session).await, wake);
    history.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &history, None).await;
    let second = next_wake(&mut bus, session).await;
    history.extend([
        Message::assistant_text(&text(&events)),
        Message::user(&second),
    ]);
    provider.set_reasoning_effort("high").unwrap();
    let mut turn = Turn::start_with(&provider, &history).await;
    turn.read_until(is_text).await;
    assert_eq!(fake.launches().len(), 1, "kept for its follow-up");
    turn.push("steer", SoftInterruptSource::User);
    tokio::time::sleep(Duration::from_millis(600)).await;
    std::fs::write(fake.root.join("exit"), "").unwrap();
    turn.read_until(|_| false).await;
    // Nothing but talk happened there, so the follow-up goes on.
    assert!(errors(&turn.events).is_empty(), "{:?}", turn.events);
    assert_eq!(turn.queued(), ["steer"]);
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    assert!(launches[1]["argv"].to_string().contains("\"high\""));
    provider.shutdown().await;
}

/// A daemon restart, on the same account or another. A steer the CLI answered
/// before it is history for the next daemon. One the CLI only held is still in
/// jcode's queue, and the next daemon sends it once.
#[tokio::test]
async fn steer_crosses_a_daemon_restart_and_an_account_change_once() {
    for (moved, answered) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("moved {moved}, answered {answered}");
        let fake = Fake::new();
        let first = replay::two_accounts(&fake);
        let prompt = if answered {
            "steps 0 late"
        } else {
            "steps 0 stuck"
        };
        let mut turn = Turn::start(&first, prompt).await;
        turn.read_until(is_text).await;
        turn.push("text steer", SoftInterruptSource::User);
        child_read(&fake, |line| says(line, "text steer")).await;
        let mut history = vec![Message::user(prompt)];
        if answered {
            turn.read_until(|_| false).await;
            let injected = turn.at(is_injection);
            history.extend([
                Message::assistant_text(&text(&turn.events[..injected])),
                Message::user("text steer"),
                Message::assistant_text(&text(&turn.events[injected..])),
            ]);
        } else {
            turn.stream = Box::pin(futures::stream::empty());
        }
        first.shutdown().await;
        let left: &[&str] = if answered { &[] } else { &["text steer"] };
        assert_eq!(turn.queued(), left, "{case}");

        let second = replay::two_accounts(&fake);
        if moved {
            replay::use_account(&second, "b");
        }
        let input = if answered { "text next" } else { "text steer" };
        history.push(Message::user(input));
        let stored = rewind::session_id(&turn.events).to_owned();
        let events = rewind::collect_with_hint(&second, &history, Some(&stored)).await;
        assert!(errors(&events).is_empty(), "{case}: {events:?}");
        assert_eq!(text(&events), "Hello from fake claude", "{case}");
        assert!(!events.iter().any(is_injection), "{case}");
        let sent = prompts(&fake);
        assert_eq!(sent.len(), 3, "{case}: {sent:?}");
        let new_input = sent[2].rsplit("</previous_conversation>").next().unwrap();
        assert_eq!(new_input.trim(), input, "{case}: {sent:?}");
        second.shutdown().await;
    }
}

#[tokio::test]
async fn steer_cancelled_while_queued_never_runs() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut turn = Turn::start(&provider, "steps 1").await;
    turn.read_until(is_tool_start).await;
    turn.push("a notice", SoftInterruptSource::BackgroundTask);
    turn.push("never mind", SoftInterruptSource::User);
    child_read(&fake, |line| says(line, "never mind")).await;
    turn.queue
        .lock()
        .unwrap()
        .retain(|m| m.content != "never mind");
    child_read(&fake, |line| is_control(line, "cancel_async_message")).await;
    finish_step(&fake, 1);
    turn.read_until(|_| false).await;

    assert!(!turn.injected(), "{:?}", turn.events);
    assert_eq!(text(&turn.events), "final");
    assert!(ended(&turn.events));
    assert_eq!(turn.queued(), ["a notice"], "notices wait for the turn end");
    assert_eq!(prompts(&fake), ["steps 1", "never mind"]);
    provider.shutdown().await;
}

/// Stop with a steer still inside the CLI. A plain interrupt would leave it
/// there to run by itself, so it is withdrawn first or the CLI is replaced.
#[tokio::test]
async fn stop_takes_an_unstarted_steer_back_from_the_cli() {
    for (options, launches) in [("steps 1", 1), ("steps 1 nocancel", 2)] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut turn = Turn::start(&provider, options).await;
        turn.read_until(is_tool_start).await;
        turn.push("too late", SoftInterruptSource::User);
        child_read(&fake, |line| says(line, "too late")).await;
        turn.stream = Box::pin(futures::stream::empty());

        let history = [Message::user(options), Message::user("text")];
        let events = run_turn(&provider, &history, None).await;
        assert!(!text(&events).contains("too late"), "{events:?}");
        assert!(ended(&events) && !events.iter().any(is_injection));
        assert_eq!(turn.queued(), ["too late"], "left for its client");
        assert_eq!(fake.launches().len(), launches, "{options}");
        let order: Vec<Value> = fake
            .inputs()
            .iter()
            .map(|row| row["message"]["request"]["subtype"].clone())
            .filter(|kind| kind == "cancel_async_message" || kind == "interrupt")
            .collect();
        assert_eq!(order, ["cancel_async_message", "interrupt"]);
        provider.shutdown().await;
    }
}

/// A CLI that never starts the steer, or dies first, must not hang or fail the
/// turn. The steer stays queued, so the agent delivers it at the turn's end as
/// before, and the CLI has given it up by then.
#[tokio::test]
async fn steer_the_cli_never_starts_is_left_for_the_turn_end() {
    for (options, withdrawn) in [("steps 0 stuck", true), ("steps 0 dies", false)] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut turn = Turn::start(&provider, options).await;
        turn.read_until(is_text).await;
        turn.push("anyone there", SoftInterruptSource::User);
        turn.read_until(is_end).await;
        let asked = fake
            .inputs()
            .iter()
            .any(|row| is_control(&row["message"], "cancel_async_message"));
        assert_eq!(asked, withdrawn, "{options}: before the turn ends");
        turn.read_until(|_| false).await;
        assert!(!turn.injected());
        assert!(errors(&turn.events).is_empty(), "{:?}", turn.events);
        assert_eq!(turn.at(is_end), turn.events.len() - 1);
        assert_eq!(turn.queued(), ["anyone there"]);
        assert_eq!(fake.launches().len(), 1);
        provider.shutdown().await;
    }
}
