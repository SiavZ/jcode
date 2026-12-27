// Purpose: Prove input the disk refused stays safe where its retry meets approvals, a reload's wakes, a usage limit and a kill.
// Invariants: Only saves of the one session fail. A gated command counts as run only when it wrote its line.
use super::super::super::super::parked_wait_hosts::{host, start_turn, terminal};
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

/// A relay prompt was queued while its app was there, so it never takes the
/// session over: not at its first try, which the disk refuses, nor at the next.
#[test]
fn a_retried_relay_prompt_never_takes_the_session_over() {
    let mut wrong = Vec::new();
    for (app, expected) in [("stays", (1, 0)), ("none", (2, 0))] {
        for killed in [true, false] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            // The turn it joined fails before it reads the queue.
            let cli = Cli::new("EB");
            let id = idle_session();
            let (session, sent) = (id.clone(), cli.clone());
            daemon(&cli, move |server| async move {
                let first = host(&server, &session, false).await;
                let mut watching = terminal(&server, &session).await;
                let swarm = context(&server);
                let turn = run_live_turn_if_idle(&session, "plan", None, &server.sessions, swarm);
                assert!(turn.await);
                asked(&sent, 1).await;
                assert!(relay(&server, &session, DONE).await.contains("queued"));
                first.disconnect().await;
                disk(&session, false);
                sent.gate.add_permits(1);
                lines(&mut watching, Duration::from_secs(1)).await;
                assert_eq!(runs(&sent, DONE), 0);
                if !killed {
                    let _app = match app {
                        "stays" => Some(host(&server, &session, false).await),
                        _ => None,
                    };
                    disk(&session, true);
                    pass(DAY / 4).await;
                }
            });
            if killed {
                let session = id.clone();
                daemon(&cli.restarted(), move |server| async move {
                    let _watching = terminal(&server, &session).await;
                    let _app = match app {
                        "stays" => Some(host(&server, &session, false).await),
                        _ => None,
                    };
                    disk(&session, true);
                    pass(DAY / 4).await;
                });
            }
            let seen = (cli.sent().len() - 1, ran());
            let saved = Session::load(&id).unwrap();
            let held = saved.messages.iter().map(|m| m.content_preview());
            let held = held.filter(|text| text.contains(DONE)).count();
            if seen != expected || held != 1 {
                wrong.push((app, killed, seen, cli.sent()));
            }
        }
    }
    assert!(wrong.is_empty(), "(app, killed, (sent, ran)): {wrong:#?}");
}

/// The limit comes while the disk takes no save of the session, or no record of
/// the wait, or it stops to take that record later. The person hears of the
/// limit, and the turn goes on once when the disk works. Only a wait that never
/// reached the disk ends with a kill, and the person was told so.
#[test]
fn a_limit_during_a_disk_failure_is_not_lost() {
    let mut seen = Vec::new();
    for fails in ["session", "wait", "wait, later"] {
        for killed in [false, true] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            let cli = Cli::new("H");
            let id = idle_session();
            let (session, sent) = (id.clone(), cli.clone());
            let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
            std::fs::create_dir_all(&waits).unwrap();
            let folder = move |mode| {
                let mode = std::fs::Permissions::from_mode(mode);
                std::fs::set_permissions(&waits, mode).unwrap();
            };
            let works = folder.clone();
            let (told, early) = daemon(&cli, move |server| async move {
                let mut client = terminal(&server, &session).await;
                let swarm = context(&server);
                let turn = run_live_turn_if_idle(&session, DONE, None, &server.sessions, swarm);
                assert!(turn.await);
                asked(&sent, 1).await;
                match fails {
                    "session" => disk(&session, false),
                    "wait" => folder(0o500),
                    _ => {}
                }
                sent.gate.add_permits(1);
                let told = lines(&mut client, Duration::from_secs(60)).await;
                if fails == "wait, later" {
                    folder(0o500);
                }
                if fails != "session" {
                    pass(2 * RESET).await;
                }
                let early = sent.sent().len();
                if !killed {
                    disk(&session, true);
                    folder(0o700);
                    pass(DAY / 2).await;
                }
                (told, early)
            });
            disk(&id, true);
            works(0o700);
            for _ in 0..2 {
                restart(&cli, &id, DAY / 2);
            }
            let limit = |(line, waits): &(String, bool)| line.contains("Usage limit") && *waits;
            let warned = told.iter().any(|(line, _)| line.contains("a restart"));
            let limit = told.len() == 1 && told.iter().all(limit);
            seen.push((fails, killed, limit, warned, early, cli.sent().len()));
        }
    }
    let expected = [
        ("session", false, true, false, 1, 2),
        ("session", true, true, false, 1, 2),
        ("wait", false, true, true, 1, 2),
        ("wait", true, true, true, 1, 1),
        ("wait, later", false, true, false, 1, 2),
        ("wait, later", true, true, false, 1, 2),
    ];
    assert_eq!(
        seen, expected,
        "(fails, killed, told of it, warned, sent while it failed, sent)"
    );
}

/// The wait is only in memory when the app that answers the session's approvals
/// leaves. Nothing is sent while it is away. Once it is back the turn goes on,
/// once, whenever the disk works again. A person's prompt takes the turn over.
#[test]
fn a_wait_only_in_memory_outlives_its_approving_app() {
    let mut seen = Vec::new();
    for case in [
        "back before the disk",
        "back after the disk",
        "back after a restart",
        "a terminal looks in",
        "a person prompts",
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        let id = idle_session();
        let (session, sent) = (id.clone(), cli.clone());
        let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
        std::fs::create_dir_all(&waits).unwrap();
        let folder = move |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&waits, mode).unwrap();
        };
        let (away, unloaded) = daemon(&cli, move |server| async move {
            let mut app = host(&server, &session, false).await;
            folder(0o500);
            start_turn(&server, &session, "deploy the release").await;
            app.until(parked).await;
            // Its lifecycle may stay until the disk holds the wait.
            drop((app.reader, app.writer));
            pass(2 * RESET).await;
            if case == "a terminal looks in" {
                let looks = terminal(&server, &session).await;
                drop((looks.reader, looks.writer));
                pass(2 * RESET).await;
            }
            let away = sent.sent().len();
            let mut app = None;
            match case {
                "back before the disk" => {
                    app = Some(host(&server, &session, false).await);
                    pass(DAY / 4).await;
                    assert_eq!(sent.sent().len(), away, "sent without its record");
                }
                "a person prompts" => {
                    let mut person = terminal(&server, &session).await;
                    let prompt = json!({"type":"message","id":2,"content":DONE});
                    person.send(&prompt.to_string()).await;
                    let done = |event: &_| matches!(event, ServerEvent::Done { id: 2 });
                    person.until(done).await;
                    drop((person.reader, person.writer));
                    pass(DAY / 4).await;
                }
                _ => {}
            }
            folder(0o700);
            pass(DAY / 4).await;
            let unloaded = !server.sessions.read().await.contains_key(&session);
            if ["back after the disk", "a terminal looks in"].contains(&case) {
                assert_eq!(sent.sent().len(), away, "sent while the app is away");
                app = Some(host(&server, &session, false).await);
                pass(DAY / 4).await;
            }
            drop(app);
            (away, unloaded)
        });
        if case == "back after a restart" {
            let (session, sent) = (id.clone(), cli.clone());
            daemon(&cli.restarted(), move |server| async move {
                assert_eq!(sent.sent().len(), 1, "sent while the app is away");
                let _app = host(&server, &session, false).await;
                pass(DAY / 4).await;
            });
        }
        restart(&cli, &id, DAY / 2);
        let prompted = runs(&cli, DONE);
        seen.push((case, away, unloaded, cli.sent().len(), prompted));
    }
    let expected = [
        ("back before the disk", 1, false, 2, 0),
        ("back after the disk", 1, true, 2, 0),
        ("back after a restart", 1, true, 2, 0),
        ("a terminal looks in", 1, true, 2, 0),
        ("a person prompts", 1, true, 2, 1),
    ];
    assert_eq!(
        seen, expected,
        "(case, sent while away, unloaded once saved, sent, person's prompts sent)"
    );
}

/// The sweep that removes idle workers keeps one whose wake waits for the disk.
/// Once the wake ran, the worker is idle and goes.
#[test]
fn a_worker_whose_wake_waits_for_the_disk_is_not_swept() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    let (session, sent) = (id.clone(), cli.clone());
    let seen = daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        let sweep = async || {
            let hour = Duration::from_secs(3600);
            let long_ago = std::time::Instant::now().checked_sub(hour).unwrap();
            if let Some(member) = server.swarm_state.members.write().await.get_mut(&session) {
                member.report_back_to_session_id = Some("owner".into());
                member.role = "agent".into();
                member.last_status_change = long_ago;
            }
            crate::server::worker_reaper::reap_idle_spawned_workers(
                &server.sessions,
                &server.swarm_state,
                &server.channel_subscriptions,
                &server.channel_subscriptions_by_session,
                &server.soft_interrupt_queues,
            )
            .await;
            // Not the count: other tests leave members in a shared folder.
            let members = server.swarm_state.members.read().await;
            !members.contains_key(&session)
        };
        disk(&session, false);
        send(&server, &session, "wake").await;
        assert_eq!(lines(&mut client, Duration::from_secs(1)).await.len(), 1);
        let waiting = sweep().await;
        disk(&session, true);
        pass(DAY / 4).await;
        (waiting, runs(&sent, DONE), sweep().await)
    });
    assert_eq!(seen, (false, 1, true), "(swept, ran, swept after it ran)");
}
