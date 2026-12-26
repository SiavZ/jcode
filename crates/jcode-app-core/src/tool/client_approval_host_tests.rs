// Purpose: Check what a session's gated calls may do once its approving host is gone, from the notes on disk alone.
// Invariants: Only a host that last declared full access, or a person's later prompt, lets them run; a failed attach changes nothing.
use super::notes::{HOSTED, LOST, path as note};
use super::*;
use crate::auth::test_sandbox::AuthTestSandbox;
use serde_json::json;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

async fn gated(session: &str) -> Result<()> {
    let ctx = ToolContext {
        session_id: session.into(),
        message_id: session.into(),
        tool_call_id: "call-1".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::AgentTurn,
    };
    admit("bash", &json!({"command": "touch x"}), &ctx, false).await
}

/// What is on disk about `session`: its lost approval, and its host.
fn notes(session: &str) -> [Option<Vec<u8>>; 2] {
    [LOST, HOSTED].map(|kind| std::fs::read(note(kind, session).unwrap()).ok())
}

fn write_note(kind: &str, session: &str) {
    crate::storage::write_bytes(&note(kind, session).unwrap(), b"").unwrap();
}

/// The next daemon has only what is on disk.
fn restart(session: &str) {
    routes().remove(session);
    super::notes::restart(session);
}

async fn asked(requests: &mut UnboundedReceiver<ClientInputRequest>) -> ToolApprovalInputRequest {
    match requests.recv().await {
        Some(ClientInputRequest::ToolApproval(request)) => request,
        _ => panic!("expected a tool approval request"),
    }
}

/// Items 1 and 17: the attach failed, or the client stopped routing before it
/// ever routed. Either way it was never this session's host.
#[tokio::test]
async fn a_failed_attach_changes_no_note_and_lifts_nothing() {
    let _home = AuthTestSandbox::new().unwrap();
    for kind in [LOST, HOSTED] {
        let session = format!("failed-attach-{kind}");
        write_note(kind, &session);
        let before = notes(&session);
        gated(&session).await.unwrap_err();
        let (client, _requests) = unbounded_channel();
        route_during_setup(&session, client.clone(), false);
        unroute(&session, &client);
        assert_eq!(notes(&session), before, "{kind}");
        gated(&session).await.expect_err(kind);
    }
}

/// Item 17: the other direction.
#[tokio::test]
async fn a_failed_attach_leaves_a_terminal_session_unasked() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "failed-attach-terminal";
    let (client, _requests) = unbounded_channel();
    route_during_setup(session, client.clone(), false);
    unroute(session, &client);
    assert_eq!(notes(session), [None, None]);
    gated(session).await.unwrap();
    restart(session);
    gated(session).await.unwrap();
}

/// Item 2: in this daemon and in the next one.
#[tokio::test]
async fn the_last_access_a_host_declared_decides_once_it_is_gone() {
    let _home = AuthTestSandbox::new().unwrap();
    let cases: [(&[Option<bool>], bool); 6] = [
        (&[Some(true)], true),
        (&[Some(false)], false),
        (&[Some(true), Some(false)], false),
        (&[Some(false), Some(true)], true),
        // Between prompts a host names no access. That declares nothing.
        (&[Some(true), None], true),
        (&[None], false),
    ];
    let mut wrong = vec![];
    for (n, (declared, runs)) in cases.into_iter().enumerate() {
        let session = format!("declared-access-{n}");
        let (client, _requests) = unbounded_channel();
        for access in declared {
            route(&session, client.clone(), *access);
        }
        unroute(&session, &client);
        for restarted in [false, true] {
            if restarted {
                restart(&session);
            }
            if gated(&session).await.is_ok() != runs {
                wrong.push((declared, restarted));
            }
        }
    }
    assert!(wrong.is_empty(), "(declared, restarted): {wrong:?}");
}

/// Item 2: a note from before the access was saved says nothing about it.
#[tokio::test]
async fn a_note_without_an_access_asks() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "note-without-access";
    write_note(HOSTED, session);
    gated(session).await.unwrap_err();
    let (client, _requests) = unbounded_channel();
    route(session, client.clone(), None);
    unroute(session, &client);
    gated(session).await.unwrap_err();
}

/// Item 2: T3 names the access of its thread in these answers.
#[tokio::test]
async fn the_answer_to_an_access_check_is_a_declaration_and_silence_is_none() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "access-check-declares";
    let mut runs = vec![];
    for answer in [Some(true), None, Some(false), None, Some(true)] {
        let (client, mut requests) = unbounded_channel();
        route(session, client.clone(), None);
        let turn = tokio::spawn(binding(session, false, true));
        let Some(ClientInputRequest::FullAccessCheck { response_tx, .. }) = requests.recv().await
        else {
            panic!("expected a full access check");
        };
        match answer {
            Some(answer) => response_tx.send(Some(answer)).unwrap(),
            None => drop(response_tx),
        }
        assert_eq!(turn.await.unwrap().full_access, answer == Some(true));
        unroute(session, &client);
        restart(session);
        runs.push(gated(session).await.is_ok());
    }
    assert_eq!(runs, [true, true, false, false, true]);
}

/// Rule A: a person takes the session over from a host that is gone, until a
/// host routes it again.
#[tokio::test]
async fn a_prompt_takes_over_only_from_a_host_that_is_gone() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "prompt-takes-over";
    for restarted in [false, true] {
        let (client, _requests) = unbounded_channel();
        route(session, client.clone(), Some(false));
        // The host's own prompt, and a terminal's beside it.
        turn_starts(session);
        unroute(session, &client);
        if restarted {
            restart(session);
        }
        gated(session).await.expect_err("the host is gone");
        turn_starts(session);
        assert_eq!(notes(session), [None, None]);
        gated(session).await.unwrap();
        restart(session);
        gated(session).await.unwrap();
    }
}

/// Item 10a: the question could not outlive the daemon, so it is not asked.
#[tokio::test]
async fn a_call_whose_note_cannot_be_written_is_refused_unasked() {
    let home = AuthTestSandbox::new().unwrap();
    let session = "note-write-fails";
    let (client, mut requests) = unbounded_channel();
    route(session, client.clone(), Some(false));
    std::fs::write(home.root().join(LOST), "").unwrap();
    let call = tokio::time::timeout(Duration::from_secs(60), gated(session)).await;
    assert!(requests.try_recv().is_err(), "the host was asked");
    call.expect("refused at once").unwrap_err();
}

/// Item 10c: nobody is asked any more once the turn was stopped.
#[tokio::test]
async fn a_stopped_question_leaves_no_note() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "stopped-question";
    let (client, mut requests) = unbounded_channel();
    route(session, client.clone(), Some(true));
    let gate = tokio::spawn(gated(session));
    let open = asked(&mut requests).await;
    assert!(notes(session)[0].is_some());
    gate.abort();
    assert!(gate.await.unwrap_err().is_cancelled());
    assert!(notes(session)[0].is_none(), "the question is still noted");
    drop(open);
    unroute(session, &client);
    gated(session).await.expect("nothing was open");
}

/// The session whose next note access hangs until the sender is dropped.
static STALL: std::sync::Mutex<Option<(String, std::sync::mpsc::Receiver<()>)>> =
    std::sync::Mutex::new(None);

pub(super) fn stall(session: &str) {
    let mut stall = STALL.lock().unwrap();
    if stall.as_ref().is_some_and(|(id, _)| id == session) {
        let (_, released) = stall.take().unwrap();
        drop(stall);
        let _ = released.recv();
    }
}

/// Items 10b and 19: a disk that hangs for one session holds up no other.
#[test]
fn a_stalled_note_holds_up_no_other_session() {
    let _home = AuthTestSandbox::new().unwrap();
    let block_on = |call: std::pin::Pin<Box<dyn Future<Output = Result<()>> + Send>>| {
        let runtime = tokio::runtime::Builder::new_current_thread();
        { runtime }.enable_all().build().unwrap().block_on(call)
    };
    let mut held_up = vec![];
    for access in ["write", "read"] {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let slow = format!("stalled-{access}");
        *STALL.lock().unwrap() = Some((slow.clone(), released));
        let stalled = std::thread::spawn(move || {
            if access == "write" {
                route(&slow, unbounded_channel().0, Some(false));
            } else {
                let _ = block_on(Box::pin(async move { gated(&slow).await }));
            }
        });
        while STALL.lock().unwrap().is_some() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (done, finished) = std::sync::mpsc::channel();
        let other = std::thread::spawn(move || {
            let (client, _requests) = unbounded_channel();
            route("not-stalled", client.clone(), Some(true));
            unroute("not-stalled", &client);
            done.send(()).unwrap();
        });
        if finished.recv_timeout(Duration::from_secs(30)).is_err() {
            held_up.push(access);
        }
        drop(release);
        stalled.join().unwrap();
        other.join().unwrap();
    }
    assert!(held_up.is_empty(), "held up by a stalled {held_up:?}");
}

/// Item 19: what the user has to repair is named, and a prompt still removes
/// the note that can be removed.
#[tokio::test]
async fn a_note_that_cannot_be_read_or_removed_is_named_and_keeps_refusing() {
    let _home = AuthTestSandbox::new().unwrap();
    for (stuck, other) in [(LOST, HOSTED), (HOSTED, LOST)] {
        let session = format!("stuck-{stuck}");
        let path = note(stuck, &session).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        write_note(other, &session);
        for typed in [false, true] {
            if typed {
                turn_starts(&session);
                assert!(!note(other, &session).unwrap().exists(), "{other} is left");
            }
            let refused = gated(&session).await.unwrap_err().to_string();
            assert!(refused.contains(&path.display().to_string()), "{refused}");
        }
        std::fs::remove_dir(&path).unwrap();
        turn_starts(&session);
        gated(&session).await.expect(stuck);
    }
}

/// Items 10c and 11: the notes go with a deleted session, and with no other.
#[tokio::test]
async fn a_restart_drops_the_notes_of_deleted_sessions_only() {
    let _home = AuthTestSandbox::new().unwrap();
    let mut kept = crate::session::Session::create(None, None);
    kept.save_prepared().unwrap();
    let [deleted, young] = ["session_deleted", "session_not_saved_yet"].map(String::from);
    for session in [&kept.id, &deleted, &young] {
        for kind in [LOST, HOSTED] {
            write_note(kind, session);
            if *session != young {
                let old = std::time::SystemTime::now() - Duration::from_secs(48 * 3600);
                let note = std::fs::File::options()
                    .write(true)
                    .open(note(kind, session).unwrap());
                note.unwrap().set_modified(old).unwrap();
            }
        }
    }
    sweep_notes().unwrap();
    assert_eq!(notes(&deleted), [None, None]);
    for session in [&kept.id, &young] {
        assert!(notes(session).iter().all(Option::is_some), "{session}");
        gated(session).await.unwrap_err();
    }
}

/// Item 11: an older bridge that is attached and never says whether it routes
/// may be a host that asks. Waiting for it grants nothing.
#[tokio::test(start_paused = true)]
async fn the_silence_of_an_older_bridge_grants_nothing() {
    let _home = AuthTestSandbox::new().unwrap();
    let mut ran = vec![];
    for case in ["silent", "left", "attach failed", "full before", "prompted"] {
        let session = format!("older-bridge-{}", case.replace(' ', "-"));
        let (client, _requests) = unbounded_channel();
        if case == "full before" {
            route(&session, client.clone(), Some(true));
            unroute(&session, &client);
        }
        route_during_setup(&session, client.clone(), true);
        if case != "attach failed" {
            bound(&session, &client);
        }
        match case {
            "left" | "attach failed" => unroute(&session, &client),
            "prompted" => turn_starts(&session),
            _ => {}
        }
        let first = gated(&session).await.is_ok();
        restart(&session);
        let again = gated(&session).await.is_ok();
        turn_starts(&session);
        ran.push((case, first, again, gated(&session).await.is_ok()));
    }
    let expected = [
        ("silent", false, false, true),
        ("left", false, false, true),
        ("attach failed", true, true, true),
        ("full before", true, true, true),
        ("prompted", true, true, true),
    ];
    assert_eq!(ran, expected, "(at first, again, after a prompt)");
}

/// Item 9: a turn that runs unasked learns of a host once that is attached,
/// and only then.
#[tokio::test]
async fn a_running_turn_is_told_of_the_host_that_comes() {
    let _home = AuthTestSandbox::new().unwrap();
    let session = "late-host";
    let bound = binding(session, false, true).await;
    assert!(bound.approver.is_none());
    let later = bound.later.expect("a host may still come");
    let arrives = tokio::spawn((later.arrives)());
    let (failed, _requests) = unbounded_channel();
    route_during_setup(session, failed.clone(), false);
    unroute(session, &failed);
    tokio::task::yield_now().await;
    assert!(!arrives.is_finished(), "a failed attach is no host");
    let (client, mut requests) = unbounded_channel();
    route(session, client.clone(), Some(false));
    tokio::time::timeout(Duration::from_secs(60), arrives)
        .await
        .expect("told of the host")
        .unwrap();
    let approver = (later.binding)().await.approver.unwrap();
    let call = tokio::spawn(approver("call-1".into(), "Bash".into(), json!({})));
    asked(&mut requests)
        .await
        .response_tx
        .send(Some(false))
        .unwrap();
    assert_eq!(call.await.unwrap(), Some(false));
}
