//! Purpose: Follow a parked wait of a session whose tool approvals a host answers, through leaving, visiting and restarted clients.
//! Invariants: Every client crosses the real client loop, each daemon ends as a kill does, and every request the provider got is counted.
use super::*;

const DEPLOY: &str = "deploy the release";

/// Attach with further fields in the Subscribe, and read the attach reply.
async fn joined(server: &Server, id: &str, more: serde_json::Value) -> Client {
    let mut subscribe = json!({"type":"subscribe","id":1,"target_session_id":id,
        "supports_turn_identity":true});
    for (key, value) in more.as_object().unwrap() {
        subscribe[key] = value.clone();
    }
    let mut client = Client::open(server, &subscribe.to_string()).await;
    client.until(attached).await;
    client
}

pub(super) async fn terminal(server: &Server, id: &str) -> Client {
    joined(server, id, json!({})).await
}

/// From now on `client` answers the session's tool approvals.
async fn routes(client: &mut Client, full: bool) {
    let route = json!({"type":"set_tool_approval","id":7,"enabled":true,"full_access":full});
    client.send(&route.to_string()).await;
    let set = |event: &_| matches!(event, ServerEvent::ToolApprovalState { id: 7, .. });
    client.until(set).await;
}

pub(super) async fn host(server: &Server, id: &str, full: bool) -> Client {
    let mut client = joined(server, id, json!({"routes_tool_approvals":true})).await;
    routes(&mut client, full).await;
    client
}

/// Start an automatic turn once nothing holds the agent. An attach that was
/// answered may still read the model list.
pub(super) async fn start_turn(server: &Server, id: &str, text: &str) {
    let started = async {
        while !run_live_turn_if_idle(id, text, None, &server.sessions, context(server)).await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let started = tokio::time::timeout(Duration::from_secs(120), started).await;
    started.expect("the turn starts");
}

/// Start a turn that hits the limit, and wait until `client` read that.
async fn limited(server: &Server, id: &str, client: &mut Client) {
    start_turn(server, id, DEPLOY).await;
    client.until(parked).await;
}

/// Items 3 and 12: whoever leaves last, the wait stays while its host is away,
/// and goes on once a host routes again.
#[test]
fn a_wait_stays_parked_until_its_host_routes_again() {
    let mut early = vec![];
    for case in [
        "a terminal opens and closes",
        "a terminal stays",
        "the host left first",
        "a phone leaves last",
        "a restart, then a terminal opens and closes",
        "a host drops before its route",
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        let id = idle_session();
        let (session, sent) = (id.clone(), cli.clone());
        let first = daemon(&cli, move |server| async move {
            if case == "a host drops before its route" {
                let mut plain = terminal(&server, &session).await;
                limited(&server, &session, &mut plain).await;
                let flag = json!({"routes_tool_approvals":true});
                let host = joined(&server, &session, flag).await;
                // Its lifecycle stays until the wait ends.
                drop((plain.reader, plain.writer));
                pass(Duration::from_secs(2)).await;
                host.disconnect().await;
                pass(DAY).await;
                return sent.sent().len();
            }
            let mut host = host(&server, &session, false).await;
            limited(&server, &session, &mut host).await;
            if case.starts_with("a restart") {
                return 1;
            }
            let more = json!({"continue_on_disconnect": case == "a phone leaves last"});
            let last = if case.starts_with("a terminal") {
                host.disconnect().await;
                joined(&server, &session, more).await
            } else {
                let last = joined(&server, &session, more).await;
                host.disconnect().await;
                last
            };
            if case != "a terminal stays" {
                last.disconnect().await;
            }
            pass(DAY / 2).await;
            sent.sent().len()
        });
        let (session, sent) = (id.clone(), cli.clone());
        let (second, routed) = daemon(&cli.restarted(), move |server| async move {
            terminal(&server, &session).await.disconnect().await;
            pass(DAY / 4).await;
            let before = sent.sent().len();
            let _host = host(&server, &session, false).await;
            pass(DAY / 4).await;
            (before, sent.sent().len())
        });
        if (first, second, routed) != (1, 1, 2) {
            early.push((case, first, second, routed));
        }
    }
    assert!(early.is_empty(), "requests sent: {early:?}");
}

/// A host that left the session full access has nothing to be asked.
#[test]
fn a_wait_goes_on_when_its_full_access_host_leaves() {
    for restarted in [false, true] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        let id = idle_session();
        let session = id.clone();
        daemon(&cli, move |server| async move {
            server.recover_headless_sessions_on_startup().await;
            let mut host = host(&server, &session, true).await;
            limited(&server, &session, &mut host).await;
            if !restarted {
                drop((host.reader, host.writer));
                pass(DAY).await;
            }
        });
        if restarted {
            daemon(&cli.restarted(), |server| async move {
                server.recover_headless_sessions_on_startup().await;
                pass(DAY).await;
            });
        }
        assert_eq!(cli.sent().len(), 2, "restarted: {restarted}");
        assert!(!usage_limit_resume::has_pending_resume(&id));
    }
}

/// Item 4: after a restart no client comes back. Only a wait whose gated calls
/// nobody has to answer goes on, and only once.
#[test]
fn a_restarted_daemon_resumes_a_wait_nobody_has_to_answer_for() {
    let home = || crate::storage::jcode_dir().unwrap();
    let mut sent = vec![];
    for case in [
        "no host",
        "a full host",
        "a host that asks",
        "a lost approval",
        "from before the notes",
        "already sent",
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        // An earlier start of this version, before the session was made.
        daemon(&cli, |server| async move {
            server.recover_headless_sessions_on_startup().await;
        });
        let id = park(&cli, DEPLOY);
        let note = |kind: &str, text: &[u8]| {
            crate::storage::write_bytes(&home().join(kind).join(&id), text).unwrap();
        };
        match case {
            "a full host" => note("approval-hosts", b"full"),
            "a host that asks" => note("approval-hosts", b"asks"),
            "a lost approval" => note("lost-approvals", b""),
            "from before the notes" => {
                std::fs::remove_file(home().join("approval-hosts.since")).ok();
            }
            "already sent" => {
                let mut state = usage_limit_resume::pending_state(&id).unwrap().unwrap();
                state.in_flight = true;
                crate::storage::write_json(&record(&id), &state).unwrap();
            }
            _ => {}
        }
        for _ in 0..2 {
            let session = id.clone();
            daemon(&cli.restarted(), move |server| async move {
                server.recover_headless_sessions_on_startup().await;
                pass(DAY / 4).await;
                assert!(!server.sessions.read().await.contains_key(&session));
            });
        }
        let alone = cli.sent().len();
        // What stayed is taken up by the next client that may.
        let session = id.clone();
        daemon(&cli.restarted(), move |server| async move {
            let _host = host(&server, &session, false).await;
            pass(DAY / 4).await;
        });
        sent.push((case, alone, cli.sent().len()));
    }
    let expected = [
        ("no host", 2, 2),
        ("a full host", 2, 2),
        ("a host that asks", 1, 2),
        ("a lost approval", 1, 2),
        ("from before the notes", 1, 2),
        ("already sent", 1, 1),
    ];
    assert_eq!(sent, expected, "(alone, once a host came)");
}

/// Item 5: the retry runs with nobody attached, and a client looks in.
#[test]
fn a_client_that_looks_in_does_not_end_a_running_retry() {
    let mut finished = vec![];
    for visitor in ["terminal", "full host", "host"] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("LG");
        let id = idle_session();
        let sent = cli.clone();
        let done = daemon(&cli, move |server| async move {
            let mut first = terminal(&server, &id).await;
            limited(&server, &id, &mut first).await;
            drop((first.reader, first.writer));
            pass(3 * RESET / 2).await;
            assert_eq!(sent.sent().len(), 2, "the retry is out");
            let look = match visitor {
                "terminal" => terminal(&server, &id).await,
                _ => host(&server, &id, visitor == "full host").await,
            };
            drop((look.reader, look.writer));
            pass(Duration::from_secs(10)).await;
            sent.gate.add_permits(1);
            pass(Duration::from_secs(60)).await;
            assert!(!server.sessions.read().await.contains_key(&id));
            // A finished turn may send requests of its own, so read its answer.
            assert_eq!(sent.sent()[0], sent.sent()[1], "the retry is the prompt");
            let saved = crate::session::Session::load(&id).unwrap();
            let saved = format!("{:?}", saved.messages);
            assert!(saved.matches("deploy the release").count() == 1, "{saved}");
            saved.contains("\"answered\"")
        });
        finished.push((visitor, done));
    }
    let expected = [("terminal", true), ("full host", true), ("host", false)];
    assert_eq!(finished, expected);
}
