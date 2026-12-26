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

fn resumes(launch: &Value) -> bool {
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
fn stored_id(events: &[StreamEvent]) -> String {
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
