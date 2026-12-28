// Purpose: Let the child die in its own follow-up after it said something, then check when that follow-up goes on.
// Invariants: It goes on once, in the session that said it, and only when nothing but text can have come of it.
use super::*;
use replay::{play, reported, sent, two_accounts};

/// The child dies in the adopted follow-up after `command` had it do more than
/// talk. The exit is reported once and nothing goes on by itself, also when the
/// session is woken again. The next prompt does.
pub(super) async fn dies_having_acted(command: &str) {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = format!("session-fake-adoptexit-{command}");
    let mut messages = vec![Message::user(command)];
    let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).contains("continued"), "{events:?}");
    assert_eq!(errors(&events).len(), 1, "{events:?}");

    // Any further wake gets its turn, as the server gives it one.
    let next = next_wake(&mut bus, &session);
    if let Ok(next) = tokio::time::timeout(Duration::from_secs(2), next).await {
        messages.push(Message::user(&next));
        let events = run_turn(&provider, &messages, None).await;
        panic!("{command}: woken again: {:?} {events:?}", sent(&fake));
    }
    assert_eq!(sent(&fake).len(), 1, "the wake is not sent as a prompt");
    assert_eq!(fake.launches().len(), 1, "{command}");

    // jcode keeps what came before the last finished tool. The rest it dropped at
    // the error, but the session has it and goes on with the next prompt.
    if command == "selfexit tool" {
        messages.extend([
            Message::assistant_text("continued"),
            Message::tool_result("toolu_last", "1\thello", false),
        ]);
    }
    messages.push(Message::user("session"));
    let events = run_turn(&provider, &messages, None).await;
    let reply = text(&events);
    assert!(
        reply.starts_with("session:resume:"),
        "{command}: {events:?}"
    );
    assert_eq!(reported(&events), 0, "{command}: {events:?}");
    assert_eq!(sent(&fake)[1..], ["session"], "{command}");
    provider.shutdown().await;
}

/// The child dies in its own follow-up while a prompt that overtook the wake
/// shows it. A child that names its prompts proves that it did not start this
/// one, which is then answered. Otherwise the exit is reported. The wake, still
/// in jcode's queue, starts a turn only for a follow-up that did nothing but talk.
#[tokio::test]
async fn a_queued_wake_is_spent_by_a_follow_up_that_acted_and_died() {
    for (command, acted, answered) in [
        ("selfexit gated", false, false),
        ("selfexit tool gated", true, false),
        ("selfexit open gated", true, false),
        // The first one ends well. The next starts, and dies, beside the prompt.
        ("selfexit twice late", false, true),
        ("selfexit twice late tool", true, true),
    ] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-overtaken-{command}");
        let mut messages = vec![Message::user(command)];
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        messages.extend([Message::assistant_text("started"), Message::user("text")]);
        let mut stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
            if text(&events) == "continued" {
                std::fs::write(fake.root.join("exit"), "").unwrap();
            }
        }
        let failed = usize::from(!answered);
        assert_eq!(errors(&events).len(), failed, "{command}: {events:?}");
        let reply = text(&events);
        assert_eq!(reply.contains("Hello from fake claude"), answered);
        // A `gated` child dies without reading the prompt, a `late` one reads it.
        let prompts = [command, "text", "text"];
        let read = if answered { 3 } else { 1 };
        assert_eq!(sent(&fake), prompts[..read], "{command}");
        let told = usize::from(answered && acted);
        assert_eq!(reported(&events), told, "{command}: {events:?}");
        assert_eq!(provider.is_stale_wake(&wake), acted, "{command}");
        provider.shutdown().await;
    }
}

/// A follow-up goes on by itself once. When that dies too, whether or not it
/// asked for a tool, the exit is reported and no other wake of it asks again.
#[tokio::test]
async fn a_queued_wake_is_spent_by_a_continuation_that_died() {
    for command in ["crash started", "crash started asks"] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-continued-{command}");
        let mut messages = vec![Message::user("selfexit")];
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        play(&fake, "A", command);
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        let events = run_turn(&provider, &messages, None).await;
        assert_eq!(errors(&events).len(), 1, "{command}: {events:?}");
        assert_eq!(sent(&fake).len(), 2, "{command}: {events:?}");
        assert!(provider.is_stale_wake(&wake), "{command}");
        provider.shutdown().await;
    }
}

/// The child died in the follow-up after it said something, but before any tool.
/// Its session goes on once: neither the first prompt nor the wake is sent again,
/// and what was said stays in the same reply. A later copy of the wake is stale.
#[tokio::test]
async fn adopted_follow_up_that_dies_after_text_goes_on_in_its_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = vec![Message::user("selfexit")];
    let (wake, _) = wake_and_turn(&provider, "session-fake-text-exit", &messages).await;
    play(&fake, "A", "acked");
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &messages, None).await;
    let first = sent(&fake);
    assert_eq!(first.len(), 2, "{first:?} {events:?}");
    assert!(first[1].contains("its notification is above"), "{first:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(text(&events), "continued\n\nanswer", "{events:?}");
    assert_eq!(fake.launches().len(), 2);
    assert!(provider.is_stale_wake(&wake), "it would run again");
    // The reply is one to jcode, and the next prompt goes on from it.
    messages.extend([
        Message::assistant_text(&text(&events)),
        Message::user("session"),
    ]);
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).starts_with("session:resume:"), "{events:?}");
    assert_eq!(sent(&fake)[2..], ["session"]);
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}

/// It goes on once: a child that dies in the continuation too ends the turn.
#[tokio::test]
async fn follow_up_that_dies_after_text_goes_on_only_once() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = vec![Message::user("selfexit")];
    let (wake, _) = wake_and_turn(&provider, "session-fake-text-twice", &messages).await;
    play(&fake, "A", "crash");
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &messages, None).await;
    let errors = errors(&events);
    assert_eq!(errors.len(), 1, "{events:?}");
    assert!(errors[0].0.contains("fake claude crashed"), "{errors:?}");
    assert_eq!(sent(&fake).len(), 2);
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}

/// Only the session that said it can go on from there. When that one cannot be
/// resumed, or the account changed meanwhile, the exit is reported and nothing
/// is sent.
#[tokio::test]
async fn follow_up_that_dies_after_text_is_not_moved_to_a_new_session() {
    for switched in [false, true] {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let mut messages = vec![Message::user("selfexit gated")];
        let session = format!("session-fake-text-moved-{switched}");
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        let mut stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
            if matches!(events.last(), Some(StreamEvent::TextDelta(_))) {
                if switched {
                    replay::use_account(&provider, "b");
                } else {
                    std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
                }
                std::fs::write(fake.root.join("exit"), "").unwrap();
            }
        }
        assert_eq!(text(&events), "continued", "{events:?}");
        let errors = errors(&events);
        assert_eq!(errors.len(), 1, "{events:?}");
        assert!(errors[0].0.contains("exited unexpectedly"), "{errors:?}");
        assert_eq!(sent(&fake), ["selfexit gated"], "{switched}");
        provider.shutdown().await;
    }
}
