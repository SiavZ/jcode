// Purpose: Prove input the disk refused stays safe where its retry meets approvals, a reload's wakes, a usage limit and a kill.
// Invariants: Only saves of the one session fail. A gated command counts as run only when it wrote its line.
use super::super::super::super::parked_wait_hosts::{host, terminal};
use super::*;

fn ran() -> usize {
    let ran = crate::storage::jcode_dir().unwrap().join("ran.txt");
    std::fs::read_to_string(ran).map_or(0, |ran| ran.lines().count())
}

/// The first try of a phone prompt takes the session over from the app that
/// left. Its retry is the same prompt, so it takes nothing from an app that
/// came in between: that one is asked, and once it left the command is refused.
/// With no such app the command runs, once.
#[test]
fn a_retried_phone_prompt_does_not_take_the_session_over_again() {
    let mut wrong = Vec::new();
    for (app, expected) in [("stays", (1, 0)), ("left again", (2, 0)), ("none", (2, 1))] {
        for killed in [true, false] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            let cli = Cli::new("B");
            let id = idle_session();
            let between = async move |server: &Server, session: &str| {
                let host = match app {
                    "none" => None,
                    _ => Some(host(server, session, false).await),
                };
                match host {
                    Some(host) if app == "left again" => {
                        host.disconnect().await;
                        None
                    }
                    host => host,
                }
            };
            let (session, sent) = (id.clone(), cli.clone());
            daemon(&cli, move |server| async move {
                let first = host(&server, &session, false).await;
                let mut watching = terminal(&server, &session).await;
                first.disconnect().await;
                disk(&session, false);
                send(&server, &session, "phone").await;
                assert_eq!(lines(&mut watching, Duration::from_secs(1)).await.len(), 1);
                assert_eq!(sent.sent().len(), 0);
                if !killed {
                    let _app = between(&server, &session).await;
                    assert_eq!(sent.sent().len(), 0);
                    disk(&session, true);
                    pass(DAY / 4).await;
                }
            });
            if killed {
                let (session, sent) = (id.clone(), cli.clone());
                daemon(&cli.restarted(), move |server| async move {
                    let _watching = terminal(&server, &session).await;
                    let _app = between(&server, &session).await;
                    assert_eq!(sent.sent().len(), 0);
                    disk(&session, true);
                    pass(DAY / 4).await;
                });
            }
            let seen = (runs(&cli, DONE), ran());
            if seen != expected {
                wrong.push((app, killed, seen, cli.sent()));
            }
        }
    }
    assert!(wrong.is_empty(), "(app, killed, (sent, ran)): {wrong:#?}");
}

/// A task that ended during a reload wakes its session while the disk refuses
/// the transcript. Whatever dies in between, its result is read once.
#[test]
fn a_reload_wake_the_disk_refused_runs_once() {
    for killed in [false, true] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("");
        let id = idle_session();
        let session = id.clone();
        // Makes the lock file whose mode stops the saves.
        daemon(&cli, move |server| async move {
            terminal(&server, &session).await.disconnect().await;
        });
        keep_for_reload(finished(&id));
        disk(&id, false);
        restart(&cli, &id, DAY / 8);
        assert_eq!(cli.sent().len(), 0, "{:?}", cli.sent());
        if killed {
            restart(&cli, &id, Duration::from_secs(5));
        }
        disk(&id, true);
        for _ in 0..2 {
            restart(&cli, &id, DAY / 4);
            assert_eq!(runs(&cli, "tests pass"), 1, "{killed}: {:?}", cli.sent());
        }
        assert_eq!(cli.sent().len(), 1, "{killed}: {:?}", cli.sent());
        assert!(!store_of(&id).exists());
    }
}

/// Once the disk works the retried input runs into the usage limit. It is then
/// the parked turn's, no longer the queue's: one retry after the reset.
#[test]
fn input_the_disk_refused_waits_once_for_a_limit() {
    for from in ["wake", "phone"] {
        for killed in [false, true] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            let cli = Cli::new("L");
            let id = idle_session();
            let (session, sent) = (id.clone(), cli.clone());
            daemon(&cli, move |server| async move {
                let mut client = terminal(&server, &session).await;
                disk(&session, false);
                send(&server, &session, from).await;
                assert_eq!(lines(&mut client, Duration::from_secs(1)).await.len(), 1);
                disk(&session, true);
                client.until(parked).await;
                assert_eq!(sent.sent().len(), 1);
                assert!(!store_of(&session).exists(), "{from}: the turn has it");
                if !killed {
                    pass(DAY / 2).await;
                }
            });
            for _ in 0..2 {
                restart(&cli, &id, DAY / 2);
                let sent = cli.sent();
                assert_eq!(sent.len(), 2, "{from} {killed}: {sent:?}");
            }
            let saved = Session::load(&id).unwrap();
            let held = saved.messages.iter().map(|m| m.content_preview());
            assert_eq!(held.filter(|text| text.contains(DONE)).count(), 1);
        }
    }
}
