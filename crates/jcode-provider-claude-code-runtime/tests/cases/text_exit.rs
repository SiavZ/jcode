// Purpose: Let the child die in its own follow-up after it said something, then check when that follow-up goes on.
// Invariants: It goes on once, in the session that said it, and only when nothing but text can have come of it.
use super::*;
use replay::{play, sent, two_accounts};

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
