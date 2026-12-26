//! Purpose: Follow what a session's gated calls may do before, while and after an approving host is responsible for it.
//! Invariants: Every step crosses the client socket, a dead daemon leaves only its disk, and a call that nobody may answer never runs.
use super::*;

/// A daemon whose turns call the gated tool once. No client is attached yet.
struct Daemon {
    fixture: SystemPromptSocketFixture,
    home: IsolatedReloadRecoveryEnv,
    file: std::path::PathBuf,
}

impl Daemon {
    fn start(home: IsolatedReloadRecoveryEnv) -> Self {
        let file = home._home.path().join("hosts.txt");
        let provider = GatedCall {
            rounds: 1,
            each: 1,
            calls: Arc::default(),
            file: file.clone(),
        };
        Self {
            fixture: SystemPromptSocketFixture::with_provider(Arc::new(provider), Arc::default()),
            home,
            file,
        }
    }

    /// Attach to `session`; `more` holds further fields of the Subscribe.
    async fn attach(&self, session: &str, more: serde_json::Value) -> Side {
        let (task, stream) = self.fixture.connect();
        let (reader, mut writer) = stream.into_split();
        let mut subscribe = json!({"type":"subscribe","id":1,"working_dir":self.home._home.path(),
            "supports_turn_identity":true,"target_session_id":session});
        for (key, value) in more.as_object().unwrap() {
            subscribe[key] = value.clone();
        }
        send(&mut writer, subscribe).await;
        (BufReader::new(reader), writer, task)
    }

    async fn attached(&self, session: &str, more: serde_json::Value) -> Side {
        let mut side = self.attach(session, more).await;
        until(&mut side.0, |e| matches!(e, ServerEvent::Done { id: 1 })).await;
        side
    }

    fn runs(&self) -> usize {
        std::fs::read_to_string(&self.file).map_or(0, |ran| ran.lines().count())
    }
}

fn host() -> serde_json::Value {
    json!({"routes_tool_approvals":true})
}

/// Send the client's route and wait until the daemon has it.
async fn routes(side: &mut Side, enabled: bool, full: bool) {
    let mut request = route(enabled);
    request["id"] = json!(70);
    request["full_access"] = json!(full);
    send(&mut side.1, request).await;
    until(&mut side.0, |e| {
        matches!(e, ServerEvent::ToolApprovalState { id: 70, .. })
    })
    .await;
}

/// Close the connection as a lost client does, and let the daemon finish it.
async fn leave(mut side: Side) {
    tokio::io::AsyncWriteExt::shutdown(&mut side.1)
        .await
        .unwrap();
    let mut rest = String::new();
    let read = tokio::io::AsyncReadExt::read_to_string(&mut side.0, &mut rest);
    let _ = tokio::time::timeout(Duration::from_secs(120), read).await;
    let _ = tokio::time::timeout(Duration::from_secs(120), side.2).await;
}

fn note(kind: &str, session: &str) -> std::path::PathBuf {
    let home = crate::storage::jcode_dir().unwrap();
    home.join(kind).join(session)
}

/// Items 1 and 17: a host whose attach failed never was this session's host.
#[tokio::test]
async fn a_host_that_failed_to_attach_changes_nothing() {
    let _lock = crate::storage::lock_test_env();
    let mut ran = vec![];
    for left in [Some("lost-approvals"), Some("approval-hosts"), None] {
        for require_live in [false, true] {
            let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
            let session = saved_session();
            if let Some(kind) = left {
                crate::storage::write_bytes(&note(kind, &session), b"").unwrap();
            }
            let stored = crate::session::session_path(&session).unwrap();
            let transcript = std::fs::read(&stored).unwrap();
            if !require_live {
                std::fs::write(&stored, "no transcript").unwrap();
            }
            let mut more = host();
            more["require_live"] = json!(require_live);
            leave(daemon.attach(&session, more).await).await;
            std::fs::write(&stored, transcript).unwrap();
            for kind in ["lost-approvals", "approval-hosts"] {
                let kept = note(kind, &session).exists();
                assert_eq!(kept, left == Some(kind), "{kind} after {left:?}");
            }
            queue_wake(&session);
            let mut terminal = daemon.attach(&session, json!({})).await;
            turn_end(&mut terminal.0, 0).await;
            terminal.2.abort();
            ran.push(daemon.runs());
        }
    }
    assert_eq!(ran, [0, 0, 0, 0, 1, 1]);
}

/// Item 1: in the bridge, a prompt that ends while the session reattaches.
#[tokio::test]
async fn a_host_that_stops_before_it_routed_lifts_nothing() {
    let _lock = crate::storage::lock_test_env();
    let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
    let session = saved_session();
    crate::storage::write_bytes(&note("lost-approvals", &session), b"").unwrap();
    let mut bridge = daemon.attached(&session, host()).await;
    routes(&mut bridge, false, false).await;
    send(&mut bridge.1, wake(&session)).await;
    turn_end(&mut bridge.0, 0).await;
    assert_eq!(daemon.runs(), 0);
    assert!(note("lost-approvals", &session).exists());
    bridge.2.abort();
}

/// How a session's last host behaved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Last {
    /// It granted full access and left.
    Full,
    /// It asks its user and left.
    Asks,
    /// Like an editor: it routed for one prompt only and is still connected.
    Editor,
}

/// The host does what `last` says. The editor's connection stays open.
async fn act(daemon: &Daemon, session: &str, last: Last) -> Option<Side> {
    let more = if last == Last::Editor {
        json!({})
    } else {
        host()
    };
    let mut side = daemon.attached(session, more).await;
    routes(&mut side, true, last == Last::Full).await;
    if last == Last::Editor {
        routes(&mut side, false, false).await;
        return Some(side);
    }
    leave(side).await;
    None
}

/// Rules A and B, items 2 and 16, in one daemon: how often the tool ran after a
/// wake, a person's prompt, a second wake, and a wake once a host is back that
/// says no.
#[tokio::test]
async fn an_automatic_turn_runs_gated_calls_only_as_the_last_host_left_them() {
    let _lock = crate::storage::lock_test_env();
    let mut all = vec![];
    for last in [Last::Full, Last::Asks, Last::Editor] {
        let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
        let session = saved_session();
        let mut terminal = daemon.attached(&session, json!({})).await;
        let _editor = act(&daemon, &session, last).await;
        let mut ran = vec![];
        for request in [
            wake(&session),
            json!({"type":"message","id":8,"content":"go on"}),
            wake(&session),
        ] {
            let done = if request["id"] == 8 { 8 } else { 0 };
            send(&mut terminal.1, request).await;
            turn_end(&mut terminal.0, done).await;
            ran.push(daemon.runs());
        }
        let mut back = daemon.attached(&session, host()).await;
        routes(&mut back, true, false).await;
        send(&mut terminal.1, wake(&session)).await;
        let asked = until(&mut back.0, |e| {
            matches!(turn_payload(e.clone()), ServerEvent::ToolApproval { .. })
        })
        .await;
        let ServerEvent::ToolApproval { request_id, .. } = turn_payload(asked) else {
            unreachable!()
        };
        let no =
            json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":false});
        send(&mut back.1, no).await;
        turn_end(&mut terminal.0, 0).await;
        ran.push(daemon.runs());
        all.push((last, ran));
        terminal.2.abort();
        back.2.abort();
    }
    let expected = [
        (Last::Full, vec![1, 2, 3, 3]),
        (Last::Asks, vec![0, 1, 2, 2]),
        (Last::Editor, vec![0, 1, 2, 2]),
    ];
    assert_eq!(all, expected);
}

/// The same after the daemon died, also with the host still connected then.
#[test]
fn the_next_daemon_gives_the_same_answer_from_the_disk() {
    const CHILD: &str = "JCODE_LAST_HOST_CHILD";
    let cases = [
        ("full", Last::Full, 1),
        ("asks", Last::Asks, 0),
        ("editor", Last::Editor, 0),
    ];
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    if let Some(report) = jcode_env::var_os(CHILD) {
        let case = jcode_env::var("JCODE_LAST_HOST_CASE").unwrap();
        let connected = jcode_env::var_os("JCODE_LAST_HOST_CONNECTED").is_some();
        let (_, last, _) = cases.into_iter().find(|(name, ..)| *name == case).unwrap();
        runtime().block_on(async {
            let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
            let session = saved_session();
            let _side = if connected {
                let mut side = daemon.attached(&session, host()).await;
                routes(&mut side, true, last == Last::Full).await;
                Some(side)
            } else {
                act(&daemon, &session, last).await
            };
            let home = daemon.home._home.path().display();
            std::fs::write(report, format!("{home}\n{session}")).unwrap();
            // Killed: nothing cleans up.
            std::process::exit(0);
        });
    }
    let _lock = crate::storage::lock_test_env();
    let test = std::thread::current().name().unwrap().to_owned();
    for (case, _, expected) in cases {
        for connected in [false, true] {
            let home = IsolatedReloadRecoveryEnv::new();
            let report = home._home.path().join("report");
            let mut child = jcode_env::command(std::env::current_exe().unwrap());
            child
                .args([&test, "--exact", "--nocapture", "--test-threads=1"])
                .env(CHILD, &report)
                .env("JCODE_LAST_HOST_CASE", case)
                .env("TMPDIR", home._home.path());
            if connected {
                child.env("JCODE_LAST_HOST_CONNECTED", "1");
            }
            let child = child.output().unwrap();
            let stderr = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{stderr}");
            let report = std::fs::read_to_string(report).unwrap();
            let (dead_home, session) = report.split_once('\n').unwrap();
            crate::env::set_var("JCODE_HOME", dead_home);
            let ran = runtime().block_on(async {
                queue_wake(session);
                let daemon = Daemon::start(home);
                let mut terminal = daemon.attach(session, json!({})).await;
                turn_end(&mut terminal.0, 0).await;
                let woken = daemon.runs();
                let typed = json!({"type":"message","id":8,"content":"go on"});
                send(&mut terminal.1, typed).await;
                turn_end(&mut terminal.0, 8).await;
                terminal.2.abort();
                (woken, daemon.runs())
            });
            let label = format!("{case}, connected: {connected}");
            assert_eq!(ran, (expected, expected + 1), "{label}");
        }
    }
}

/// Item 7: the bridge keeps the question until its attach is done, and sends
/// its route before the answer.
#[tokio::test]
async fn a_route_that_asks_again_keeps_the_open_access_check() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let session = saved_session();
    queue_wake(&session);
    let provider = Native::default();
    let fixture =
        SystemPromptSocketFixture::with_provider(Arc::new(provider.clone()), Arc::default());
    let (mut reader, mut writer, task) = attach(&fixture, &home, &session, true).await;
    let event = until(&mut reader, |e| {
        matches!(e, ServerEvent::FullAccessCheck { .. })
    })
    .await;
    let ServerEvent::FullAccessCheck { request_id } = event else {
        unreachable!()
    };
    let mut idle = route(true);
    idle["checks_access"] = json!(true);
    send(&mut writer, idle).await;
    let granted =
        json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":true});
    send(&mut writer, granted).await;
    until(&mut reader, |e| {
        matches!(e, ServerEvent::ToolApproval { .. })
    })
    .await;
    task.abort();
    let bindings = provider.bindings.lock().unwrap();
    let access: Vec<_> = bindings.iter().map(|bound| bound.full_access).collect();
    assert_eq!(access, [true]);
}

/// Item 11: a bridge from before `routes_tool_approvals` names itself `acp` and
/// drops what the daemon asks before its attach is done.
#[tokio::test]
async fn a_queued_wake_waits_for_the_route_of_an_older_bridge() {
    let _lock = crate::storage::lock_test_env();
    let old = json!({"client_instance_id":"acp"});
    for allow in [false, true] {
        let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
        let session = saved_session();
        queue_wake(&session);
        let mut bridge = daemon.attached(&session, old.clone()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(daemon.runs(), 0, "ran before the bridge could route");
        // Reads on from the attach reply: a question sent before this is lost.
        routes(&mut bridge, true, false).await;
        let asked = until(&mut bridge.0, |e| {
            matches!(e, ServerEvent::ToolApproval { .. })
        })
        .await;
        let ServerEvent::ToolApproval { request_id, .. } = asked else {
            unreachable!()
        };
        let answer =
            json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":allow});
        send(&mut bridge.1, answer).await;
        turn_end(&mut bridge.0, 0).await;
        assert_eq!(daemon.runs(), usize::from(allow));
        bridge.2.abort();
    }
    // An editor's bridge never routes between prompts: it is no host yet.
    let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
    let session = saved_session();
    let mut editor = daemon.attached(&session, old).await;
    routes(&mut editor, false, false).await;
    assert!(!note("approval-hosts", &session).exists());
    send(&mut editor.1, wake(&session)).await;
    turn_end(&mut editor.0, 0).await;
    assert_eq!(daemon.runs(), 1);
    editor.2.abort();
}

/// Item 11: the same bridge never says whether it routes. The wake's call gives
/// up waiting for it and does not run, and a person's prompt goes on.
#[tokio::test]
async fn a_queued_wake_runs_nothing_while_an_older_bridge_stays_silent() {
    let _lock = crate::storage::lock_test_env();
    let daemon = Daemon::start(IsolatedReloadRecoveryEnv::new());
    let session = saved_session();
    queue_wake(&session);
    let mut bridge = daemon
        .attach(&session, json!({"client_instance_id":"acp"}))
        .await;
    turn_end(&mut bridge.0, 0).await;
    assert_eq!(daemon.runs(), 0, "nobody was asked");
    let typed = json!({"type":"message","id":8,"content":"go on"});
    send(&mut bridge.1, typed).await;
    turn_end(&mut bridge.0, 8).await;
    assert_eq!(daemon.runs(), 1);
    bridge.2.abort();
}
