// Purpose: End a follow-up's turn in every way but success, then check it goes on or is reported, once.
// Invariants: Never lose a follow-up without a word and never report or repeat a finished one.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use replay::{assert_only_input, limited_follow_up, play, reported, sent, two_accounts};
use rewind::{collect_with_hint, session_id};

/// Every notice about a follow-up: continued, not continued or left behind.
fn notices(events: &[StreamEvent]) -> usize {
    let own = |event: &&StreamEvent| {
        matches!(event,
        StreamEvent::StatusDetail { detail } if detail.contains("its own follow-up"))
    };
    events.iter().filter(own).count()
}

fn stop_playing(fake: &Fake, word: &str) {
    std::fs::remove_file(fake.root.join(format!("play-{word}"))).unwrap();
}

/// The retry finishes on the resumed session, which had the follow-up. The
/// next prompt has nothing to report.
#[tokio::test]
async fn follow_up_finished_on_its_resumed_session_is_not_reported() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (_, mut messages) =
        limited_follow_up(&provider, "session-fake-resumed-finish", "selflimit").await;
    messages.push(Message::user("text"));
    play(&fake, "text", "limit");
    run_turn(&provider, &messages, None).await;
    stop_playing(&fake, "text");
    provider.set_reasoning_effort("low").unwrap();
    for _ in 0..2 {
        let events = run_turn(&provider, &messages, None).await;
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(notices(&events), 0, "{events:?}");
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user("text"),
        ]);
    }
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}

/// The follow-up hit the limit with nobody listening and only prompts showed
/// it, each rejected too, with or without saved rounds. The next account's
/// session runs the newest prompt and the follow-up is reported once.
#[tokio::test]
async fn follow_up_shown_by_rejected_prompts_is_reported_after_a_switch() {
    for (case, rejected) in [vec!["limit"], vec!["authfail"], vec!["selfwork 2", "limit"]]
        .into_iter()
        .enumerate()
    {
        let fake = Fake::new();
        let provider = two_accounts(&fake);
        let session = format!("session-fake-beside-{case}");
        let mut messages = vec![Message::user("selflimit")];
        let (wake, _) = wake_and_turn(&provider, &session, &messages).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        for command in rejected {
            messages.push(Message::user("text"));
            play(&fake, "text", command);
            let shown = run_turn(&provider, &messages, None).await;
            assert!(!errors(&shown).is_empty(), "{shown:?}");
            if command == "selfwork 2" {
                messages.extend(history_continuity::saved_round(&shown, &text(&shown)));
            }
        }
        stop_playing(&fake, "text");
        replay::use_account(&provider, "b");
        for expected in [1, 0] {
            let events = run_turn(&provider, &messages, None).await;
            assert_eq!(text(&events), "Hello from fake claude", "{case}");
            assert_eq!(reported(&events), expected, "{case}: {events:?}");
            messages.extend([
                Message::assistant_text(&text(&events)),
                Message::user("text"),
            ]);
        }
        provider.shutdown().await;
    }
}

/// Signing in failed where the follow-up went on, so it goes on elsewhere.
#[tokio::test]
async fn continuation_that_could_not_sign_in_continues_on_the_other_account() {
    let fake = Fake::new();
    let provider = two_accounts(&fake);
    let (wake, messages) =
        limited_follow_up(&provider, "session-fake-signed-out", "selflimit").await;
    replay::use_account(&provider, "b");
    play(&fake, "This", "authfail");
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(errors(&events).len(), 1, "{events:?}");
    stop_playing(&fake, "This");
    replay::use_account(&provider, "a");
    assert!(!provider.is_stale_wake(&wake), "jcode runs its turn again");
    follow_up::continued_in_a_new_session(&fake, &provider, &messages).await;
    assert!(provider.is_stale_wake(&wake), "finished");
    provider.shutdown().await;
}

/// The child died in the follow-up before any output.
#[tokio::test]
async fn adopted_follow_up_that_dies_silently_goes_on_in_its_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = vec![Message::user("selfexit quiet")];
    let (wake, _) = wake_and_turn(&provider, "session-fake-quiet-exit", &messages).await;
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    let sent = sent(&fake);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("its notification is above"), "{sent:?}");
    provider.shutdown().await;
}

/// The daemon restarts while a limited follow-up waits for the reset. Its
/// wake alone goes on in the resumed session. A new session, which cannot
/// tell whether the user left that branch, reports it, and so does a prompt.
#[tokio::test]
async fn follow_up_of_an_earlier_daemon_is_continued_or_reported_once() {
    for (resumes, with_prompt) in [(true, false), (false, false), (true, true), (false, true)] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("selflimit")];
        let session = format!("session-fake-daemon-{resumes}-{with_prompt}");
        let (wake, first) = wake_and_turn(&provider, &session, &messages).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
        run_turn(&provider, &messages, None).await;
        provider.shutdown().await;

        let hint = resumes.then(|| session_id(&first));
        let provider = fake.provider();
        assert!(!provider.is_stale_wake(&wake), "jcode runs its turn");
        if with_prompt {
            messages.push(Message::user("text"));
        }
        let events = collect_with_hint(&provider, &messages, hint).await;
        assert!(errors(&events).is_empty(), "{events:?}");
        let asked = sent(&fake);
        let continued = resumes && !with_prompt;
        assert_eq!(notices(&events), usize::from(!continued), "{events:?}");
        assert_eq!(asked.len(), 1 + usize::from(continued || with_prompt));
        if continued {
            assert!(asked[1].contains("its notification is above"), "{asked:?}");
        } else if with_prompt {
            assert_eq!(text(&events), "Hello from fake claude");
        } else {
            assert!(rewind::not_continued(&events), "{events:?}");
        }

        assert!(provider.is_stale_wake(&wake), "taken up, so spent here too");
        messages.extend([
            Message::assistant_text(&text(&events)),
            Message::user(&wake),
        ]);
        let events = collect_with_hint(&provider, &messages, hint).await;
        assert_eq!(notices(&events), 0, "{events:?}");
        assert_eq!(sent(&fake).len(), asked.len(), "once");
        provider.shutdown().await;
    }
}

/// A prompt the user stopped before the daemon restarted is not run beside
/// the next one: the resumed session has it, a new one gets it as history.
#[tokio::test]
async fn stopped_prompt_is_not_new_input_after_a_daemon_restart() {
    for resumes in [true, false] {
        let fake = Fake::new();
        let provider = fake.provider();
        let mut messages = vec![Message::user("slow")];
        let mut stream = provider
            .complete(&messages, &tools(), SYSTEM, None)
            .await
            .unwrap();
        let mut events = Vec::new();
        while !matches!(events.last(), Some(StreamEvent::SessionId(_))) {
            events.push(stream.next().await.expect("the turn starts").unwrap());
        }
        while sent(&fake).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(stream);
        provider.shutdown().await;
        if !resumes {
            std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
        }

        let provider = fake.provider();
        messages.push(Message::user("text"));
        let hint = session_id(&events);
        let events = collect_with_hint(&provider, &messages, Some(hint)).await;
        assert_eq!(text(&events), "Hello from fake claude", "{resumes}");
        let sent = sent(&fake);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_only_input(&sent[1], "text", "slow");
        provider.shutdown().await;
    }
}
