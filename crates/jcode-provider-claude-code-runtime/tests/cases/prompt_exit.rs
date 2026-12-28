// Purpose: Let the child die in its own follow-up, before or while a turn reads it, with and without a prompt beside it.
// Invariants: A prompt the CLI never read is answered once. A follow-up that may have acted is reported once and never goes on.
use super::*;
use replay::{play, reported, sent};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What a follow-up did besides talking, if anything, and whether that counts
/// as acting. `quiet` shows nothing at all.
const KINDS: [(&str, bool); 8] = [
    ("", false),
    ("quiet", false),
    ("tool", true),
    ("open", true),
    ("writing", true),
    ("quiet writing", true),
    ("quiet asks", true),
    ("quiet calls", true),
];

/// A session whose child acknowledged its prompt and now holds a follow-up of
/// `kind`. It dies when the `exit` file appears.
async fn holding(
    provider: &ClaudeCodeProvider,
    kind: &str,
    case: &str,
) -> (Vec<Message>, String, String) {
    let command = format!("selfexit acks gated {kind}");
    let messages = vec![Message::user(&command)];
    let (wake, _) = wake_and_turn(provider, &format!("session-fake-{case}"), &messages).await;
    // All it does before it waits is written by now.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let messages = vec![messages[0].clone(), Message::assistant_text("started")];
    (messages, wake, command)
}

/// Run a turn whose child dies before the turn starts, or once it reads.
async fn turn_around_exit(
    fake: &Fake,
    provider: &ClaudeCodeProvider,
    messages: &[Message],
    dead_first: bool,
) -> Vec<StreamEvent> {
    let exit = async {
        if !dead_first {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        std::fs::write(fake.root.join("exit"), "").unwrap();
    };
    if dead_first {
        exit.await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        run_turn(provider, messages, None).await
    } else {
        tokio::join!(run_turn(provider, messages, None), exit).0
    }
}

/// The user's prompt overtook the wake and the child died without reading it.
/// The resumed session answers it, once. A follow-up that only talked still goes
/// on with its own wake. One that may have acted is reported and over.
#[tokio::test]
async fn a_prompt_beside_a_follow_up_that_dies_is_answered_once() {
    let mut wrong = Vec::new();
    for (kind, acted) in KINDS {
        for dead_first in [true, false] {
            let case = format!("{kind}, dead first: {dead_first}");
            let fake = Fake::new();
            let provider = fake.provider();
            let (mut messages, wake, command) = holding(&provider, kind, &case).await;
            messages.push(Message::user("session"));
            let events = turn_around_exit(&fake, &provider, &messages, dead_first).await;
            let got = (
                sent(&fake),
                text(&events).contains("session:resume:"),
                errors(&events).len(),
                reported(&events),
                provider.is_stale_wake(&wake),
            );
            let expected = (
                vec![command.clone(), "session".into()],
                true,
                0,
                usize::from(acted),
                acted,
            );
            if got != expected {
                wrong.push(format!("{case}: {got:?}"));
            } else if !acted {
                messages.extend([
                    Message::assistant_text(&text(&events)),
                    Message::user(&wake),
                ]);
                let events = run_turn(&provider, &messages, None).await;
                let prompts = sent(&fake);
                if prompts.len() != 3
                    || !prompts[2].contains("its notification is above")
                    || !errors(&events).is_empty()
                    || !provider.is_stale_wake(&wake)
                {
                    wrong.push(format!("{case}, its wake: {prompts:?} {events:?}"));
                }
            } else if !dead_first && matches!(kind, "tool" | "open") {
                // The reply has the call of the dead child, and its result. The
                // session that answered goes on from that.
                messages.extend(history_continuity::saved_round(&events, &text(&events)));
                messages.push(Message::user("text"));
                run_turn(&provider, &messages, None).await;
                if sent(&fake).last().unwrap() != "text" || fake.launches().len() != 2 {
                    wrong.push(format!("{case}, next prompt: {:?}", sent(&fake)));
                }
            }
            provider.shutdown().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same with the wake's own turn. The exit is reported once and nothing goes
/// on by itself. What a dead child still asked for is not put to the user and
/// not run.
#[tokio::test]
async fn a_follow_up_that_may_have_acted_and_died_is_reported_once() {
    let mut wrong = Vec::new();
    for (kind, _) in KINDS.into_iter().filter(|(_, acted)| *acted) {
        for dead_first in [true, false] {
            let case = format!("alone {kind}, dead first: {dead_first}");
            let fake = Fake::new();
            let provider = fake.provider();
            let asked = Arc::new(AtomicUsize::new(0));
            let count = asked.clone();
            provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
                approver: Some(Arc::new(move |_, _, _| {
                    count.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async { Some(true) })
                })),
                ..Default::default()
            });
            let (mut messages, wake, command) = holding(&provider, kind, &case).await;
            messages.push(Message::user(&wake));
            let events = turn_around_exit(&fake, &provider, &messages, dead_first).await;
            let called = events
                .iter()
                .filter(|event| matches!(event, StreamEvent::NativeToolCall { .. }))
                .count();
            let got = (
                sent(&fake),
                errors(&events).len(),
                fake.launches().len(),
                provider.is_stale_wake(&wake),
                text(&events).contains("continued"),
            );
            let expected = (vec![command], 1, 1, true, !kind.contains("quiet"));
            if got != expected || dead_first && (asked.load(Ordering::SeqCst), called) != (0, 0) {
                wrong.push(format!("{case}: {got:?}, asked {asked:?}, called {called}"));
            }
            provider.shutdown().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every session that goes on starts a task whose follow-up dies again. One
/// goes on by itself, the next is reported. A prompt of the user starts anew.
#[tokio::test]
async fn follow_ups_that_keep_dying_go_on_once_in_a_row() {
    for dead_first in [true, false] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-keeps-dying-{dead_first}");
        provider.bind_session(&session);
        play(&fake, "A", "selfexit acks");
        let mut bus = jcode_base::bus::Bus::global().subscribe();
        let mut messages = Vec::new();
        for round in 1..=2 {
            messages.push(Message::user("selfexit acks"));
            let mut failed = 0;
            let mut turns = 0;
            loop {
                let events = run_turn(&provider, &messages, None).await;
                failed += errors(&events).len();
                if errors(&events).is_empty() {
                    messages.push(Message::assistant_text(&text(&events)));
                }
                let next = next_wake(&mut bus, &session);
                let Ok(wake) = tokio::time::timeout(Duration::from_secs(2), next).await else {
                    break;
                };
                turns += 1;
                assert!(turns < 5, "{dead_first}: {:?}", sent(&fake));
                messages.push(Message::user(&wake));
                if dead_first {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
            }
            let prompts = sent(&fake);
            assert_eq!(prompts.len(), 2 * round, "{dead_first}: {prompts:?}");
            assert_eq!(failed, 1, "{dead_first}, round {round}");
        }
        provider.shutdown().await;
    }
}

#[tokio::test]
async fn unread_input_is_fresh_once_after_other_work_and_restart() {
    let mut wrong = vec![];
    for (tool, restart) in [(true, false), (true, true), (false, true)] {
        let fake = Fake::new();
        let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
        let session = format!("unread-{}", uuid::Uuid::new_v4());
        let mut provider = fake.provider();
        provider.bind_session(&session);
        let mut messages = vec![Message::user("text")];
        let first = run_turn(&provider, &messages, None).await;
        messages.push(Message::assistant_text(&text(&first)));
        let command = if tool { "queuedonce" } else { "queuedexit" };
        let request = format!("{command} BEGIN {} END", "x".repeat(29_000));
        messages.push(Message::user(&request));
        let events = run_turn(&provider, &messages, None).await;
        replay::assert_unread(&events);
        if tool {
            messages.extend(history_continuity::saved_round(&events, ""));
        }
        let stored = failed_restart::stored_id(&events);
        if restart {
            provider.shutdown().await;
            provider = fake.provider();
            provider.bind_session(&session);
        }
        play(&fake, command, "text");
        messages.push(Message::user("echo-prompt"));
        let events = rewind::collect_with_hint(&provider, &messages, Some(&stored)).await;
        let prompts = sent(&fake);
        let last = prompts.last().unwrap();
        let fresh = last.rsplit("</previous_conversation>\n\n").next().unwrap();
        if fresh != format!("{request}\n\necho-prompt") || last.matches("BEGIN").count() != 1 {
            wrong.push(format!(
                "tool {tool}, restart {restart}, fresh {} bytes, expected {}",
                fresh.len(),
                request.len() + 13
            ));
        }
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user("session"),
        ]);
        run_turn(&provider, &messages, None).await;
        assert_eq!(sent(&fake).last().unwrap(), "session");
        assert_eq!(sent(&fake).len(), 5);
        provider.shutdown().await;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test]
async fn unread_input_does_not_cross_reset_or_edit() {
    for reset in [false, true] {
        let fake = Fake::new();
        let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
        let provider = fake.provider();
        provider.bind_session(&format!("discard-{}", uuid::Uuid::new_v4()));
        let mut messages = vec![Message::user("queuedexit before")];
        let events = run_turn(&provider, &messages, None).await;
        replay::assert_unread(&events);
        if reset {
            provider.reset_conversation_state().await.unwrap();
        } else {
            messages[0] = Message::user("queuedexit edited");
        }
        messages.push(Message::user("echo-prompt"));
        play(&fake, "queuedexit", "text");
        run_turn(&provider, &messages, None).await;
        let prompts = sent(&fake);
        let last = prompts.last().unwrap();
        assert_eq!(
            last.rsplit("</previous_conversation>\n\n").next().unwrap(),
            "echo-prompt"
        );
        provider.shutdown().await;
    }
}

#[tokio::test]
async fn completed_receipt_survives_a_later_detached_exit() {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = "session-fake-completed-receipt";
    let mut messages = vec![Message::user("selfexit receipt")];
    let (wake, _) = wake_and_turn(&provider, session, &messages).await;
    tokio::time::sleep(Duration::from_millis(850)).await;
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let first = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&first), "RECEIPT-ONE", "{first:?}");
    assert_eq!(
        first
            .iter()
            .filter(|e| matches!(e, StreamEvent::ToolResult { .. }))
            .count(),
        1
    );
    assert!(
        !first
            .iter()
            .any(|e| matches!(e, StreamEvent::NativeToolCall { .. }))
    );
    messages.extend(history_continuity::saved_round(&first, "RECEIPT-ONE"));
    let next = next_wake(&mut bus, session).await;
    messages.push(Message::user(&next));
    play(&fake, "A", "text");
    let last = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&last), "Hello from fake claude", "{last:?}");
    assert!(errors(&last).is_empty());
    assert_eq!(sent(&fake).len(), 2);
    assert!(sent(&fake)[1].starts_with("A background task"));
    assert!(provider.is_stale_wake(&wake) && provider.is_stale_wake(&next));
    provider.shutdown().await;
}

#[tokio::test]
async fn closing_stream_before_publication_retires_stopped_input() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = vec![Message::user("text CANCELLED")];
    drop(
        provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap(),
    );
    tokio::task::yield_now().await;
    messages.extend([Message::user("echo-prompt"), Message::user("also fresh")]);
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    let prompts = sent(&fake);
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0]
            .rsplit("</previous_conversation>\n\n")
            .next()
            .unwrap(),
        "echo-prompt\n\nalso fresh"
    );
}

#[tokio::test]
async fn unread_input_survives_failed_replacement_initialization() {
    let fake = Fake::new();
    let _home = jcode_base::storage::pin_jcode_dir_to(fake.root.join("home"));
    let session = format!("startup-{}", uuid::Uuid::new_v4());
    let provider = fake.provider();
    provider.bind_session(&session);
    let mut messages = vec![Message::user("text")];
    let first = run_turn(&provider, &messages, None).await;
    messages.push(Message::assistant_text(&text(&first)));
    let init = fake.root.join("initialize.json");
    std::fs::write(&init, "{").unwrap();
    messages.push(Message::user("queuedonce KEEP"));
    let failed = run_turn(&provider, &messages, None).await;
    assert!(!errors(&failed).is_empty());
    let hint = failed_restart::stored_id(&failed);
    messages.extend(history_continuity::saved_round(&failed, ""));
    provider.shutdown().await;
    std::fs::remove_file(init).unwrap();
    play(&fake, "queuedonce", "text");
    let provider = fake.provider();
    provider.bind_session(&session);
    messages.push(Message::user("echo-prompt"));
    let answer = rewind::collect_with_hint(&provider, &messages, Some(&hint)).await;
    let prompts = sent(&fake);
    let delivered = prompts
        .last()
        .unwrap()
        .rsplit("</previous_conversation>\n\n")
        .next()
        .unwrap();
    messages.extend([
        Message::assistant_text(&text(&answer)),
        Message::user("session"),
    ]);
    run_turn(&provider, &messages, None).await;
    provider.shutdown().await;
    assert_eq!(delivered, "queuedonce KEEP\n\necho-prompt");
    assert_eq!(sent(&fake).last().unwrap(), "session");
}
