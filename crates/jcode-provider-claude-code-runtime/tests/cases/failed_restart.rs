// Purpose: Check that a session without a live child never resumes another account's Claude session.
// Invariants: The fake CLI would resume any known id, so only the runtime keeps the accounts apart.
use super::native_cases_2::with_personal_account;
use super::*;

/// How the first account's child goes away while its Claude session stays
/// known to the provider.
#[derive(Clone, Copy, Debug)]
enum Gone {
    /// It dies in a turn, and neither `--resume` nor a new session starts.
    RestartFails,
    Stopped,
}

pub(super) fn resumes(launch: &Value) -> bool {
    let argv = launch["argv"].as_array().unwrap();
    argv.iter()
        .any(|arg| arg.as_str().unwrap().starts_with("--resume="))
}

async fn after(gone: Gone, move_account: bool) -> (Fake, Vec<StreamEvent>, usize) {
    let fake = Fake::new();
    let (provider, _) = with_personal_account(&fake);
    let mut history = vec![Message::user("text")];
    let first = run_turn(&provider, &history, None).await;
    history.push(Message::assistant_text(&text(&first)));
    match gone {
        Gone::RestartFails => {
            let cannot_start = fake.root.join("cannot-start");
            std::fs::write(&cannot_start, "").unwrap();
            history.push(Message::user("crash"));
            let failed = run_turn(&provider, &history, None).await;
            assert_eq!(errors(&failed).len(), 1, "{failed:?}");
            let launches = fake.launches();
            assert_eq!(launches.len(), 3, "both restarts were tried");
            assert!(resumes(&launches[1]) && !resumes(&launches[2]));
            std::fs::remove_file(cannot_start).unwrap();
        }
        Gone::Stopped => provider.shutdown().await,
    }
    if move_account {
        let pin = AccountPin::new("personal", None);
        provider
            .set_account_pin(AccountProviderKind::ClaudeCode, Some(pin))
            .unwrap();
    }
    history.push(Message::user("session"));
    let before = fake.launches().len();
    let events = run_turn(&provider, &history, None).await;
    provider.shutdown().await;
    (fake, events, before)
}

#[tokio::test]
async fn another_account_never_resumes_the_session_of_a_child_that_is_gone() {
    for gone in [Gone::RestartFails, Gone::Stopped] {
        let (fake, events, before) = after(gone, true).await;
        let launches = fake.launches();
        assert_eq!(launches.len(), before + 1, "{gone:?}: one new child");
        let launch = &launches[before];
        assert!(!resumes(launch), "{gone:?}: {launch}");
        assert_eq!(
            launch["config_dir"],
            json!(fake.root.join("personal").display().to_string())
        );
        // The new session is given the conversation so far.
        let seen = fake.inputs().last().unwrap()["message"].to_string();
        assert!(seen.contains("previous_conversation"), "{gone:?}: {seen}");
        assert!(text(&events).starts_with("session:new:"), "{events:?}");
    }
}

/// The session id a client stores for the next daemon.
pub(super) fn stored_id(events: &[StreamEvent]) -> String {
    let id = events.iter().find_map(|event| match event {
        StreamEvent::SessionId(id) => Some(id.clone()),
        _ => None,
    });
    id.expect("a session id")
}

/// A restarted daemon has only the stored id. The window may be on another
/// account by then: that one starts its own session, and a prompt that was
/// left unanswered before the restart is still not sent as new input.
#[tokio::test]
async fn a_restarted_daemon_resumes_a_stored_session_only_on_its_account() {
    for moved in [false, true] {
        let fake = Fake::new();
        let (first, _) = with_personal_account(&fake);
        let mut history = vec![Message::user("text")];
        let events = run_turn(&first, &history, None).await;
        let stored = stored_id(&events);
        first.shutdown().await;
        history.extend([
            Message::assistant_text(&text(&events)),
            Message::user("left unanswered"),
            Message::user("session"),
        ]);
        let (second, _) = with_personal_account(&fake);
        if moved {
            let pin = AccountPin::new("personal", None);
            second
                .set_account_pin(AccountProviderKind::ClaudeCode, Some(pin))
                .unwrap();
        }
        let mut stream = second
            .complete(&history, &tools(), SYSTEM, Some(&stored))
            .await
            .unwrap();
        loop {
            let next = tokio::time::timeout(Duration::from_secs(30), stream.next()).await;
            let event = next.expect("the turn ends").expect("a last event");
            if matches!(event.unwrap(), StreamEvent::MessageEnd { .. }) {
                break;
            }
        }
        let launches = fake.launches();
        assert_eq!(resumes(&launches[1]), !moved, "{}", launches[1]);
        assert_eq!(launches.len(), 2, "moved={moved}: one new child");
        let sent = replay::sent(&fake);
        replay::assert_only_input(sent.last().unwrap(), "session", "left unanswered");
        second.shutdown().await;
    }
}

#[tokio::test]
async fn the_same_account_still_resumes_its_session() {
    for gone in [Gone::RestartFails, Gone::Stopped] {
        let (fake, events, before) = after(gone, false).await;
        assert!(resumes(&fake.launches()[before]), "{gone:?}");
        assert!(ended(&events), "{gone:?}: {events:?}");
    }
}

/// jcode was restarted while a limited follow-up waited. The CLI lost its
/// session, or the window `moved` to the other account. Returns the wake, the
/// history that ends with it and the stored session id.
async fn limited_before_a_restart(
    session: &str,
    moved: bool,
) -> (Fake, ClaudeCodeProvider, String, Vec<Message>, String) {
    let fake = Fake::new();
    let (first, _) = with_personal_account(&fake);
    let mut messages = vec![Message::user("selflimit")];
    let (wake, events) = wake_and_turn(&first, session, &messages).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    messages.extend([Message::assistant_text("started"), Message::user(&wake)]);
    let limited = run_turn(&first, &messages, None).await;
    assert_eq!(errors(&limited).len(), 1, "{limited:?}");
    first.shutdown().await;
    let (second, _) = with_personal_account(&fake);
    if moved {
        let pin = AccountPin::new("personal", None);
        second
            .set_account_pin(AccountProviderKind::ClaudeCode, Some(pin))
            .unwrap();
    } else {
        std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
    }
    (fake, second, wake, messages, stored_id(&events))
}

/// jcode checked that its history still ends with that wake and took it back.
/// The old session is out of reach, so a new one is told to check and go on.
#[tokio::test]
async fn a_restored_follow_up_goes_on_in_a_new_session() {
    for moved in [false, true] {
        let session = format!("session-fake-restored-{moved}");
        let (fake, provider, wake, messages, stored) =
            limited_before_a_restart(&session, moved).await;
        provider.take_back_wake(&wake);
        let events = rewind::collect_with_hint(&provider, &messages, Some(&stored)).await;
        let sent = replay::sent(&fake);
        assert_eq!(sent.len(), 2, "moved={moved}: {events:?}");
        assert!(sent[1].contains("User: selflimit\n"), "{sent:?}");
        assert!(sent[1].contains("not a new request from the user"));
        assert!(!sent[1].contains("(wake "), "{sent:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
        assert!(!resumes(fake.launches().last().unwrap()));
        assert!(provider.is_stale_wake(&wake), "continued once");
        provider.shutdown().await;
    }
}

/// That check vouches for the next turn alone. A wake nobody took back, one of a
/// conversation the user cleared and one whose turn they stopped run nothing.
#[tokio::test]
async fn a_restored_follow_up_the_user_left_is_not_continued() {
    for left in ["unknown", "cleared", "stopped"] {
        let session = format!("session-fake-restored-{left}");
        let (fake, provider, wake, messages, stored) =
            limited_before_a_restart(&session, false).await;
        if left != "unknown" {
            provider.take_back_wake(&wake);
        }
        if left == "cleared" {
            provider.reset_conversation_state().await.unwrap();
        }
        if left == "stopped" {
            let tools = tools();
            let turn = provider.complete(&messages, &tools, SYSTEM, Some(&stored));
            drop(turn.await.unwrap());
        }
        let events = rewind::collect_with_hint(&provider, &messages, Some(&stored)).await;
        assert_eq!(replay::sent(&fake), ["selflimit"], "{left}: {events:?}");
        assert!(text(&events).is_empty(), "{left}: {events:?}");
        provider.shutdown().await;
    }
}
