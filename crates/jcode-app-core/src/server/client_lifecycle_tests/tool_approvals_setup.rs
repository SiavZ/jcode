//! Purpose: Run a queued peer wake in a daemon whose approving host has not routed yet, or never comes back after a restart.
//! Invariants: A gated call there is asked or refused, never run unasked; a terminal's own session still runs unasked.
use super::*;

/// A saved session that no daemon has loaded.
fn saved_session() -> String {
    let mut session = crate::session::Session::create(None, None);
    session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: "start the build".into(),
            cache_control: None,
        }],
    );
    session.save().unwrap();
    session.id.clone()
}

/// A peer's message, on disk as another process leaves it.
fn queue_wake(session: &str) {
    let wake = jcode_agent_runtime::SoftInterruptMessage {
        content: "peer: run it".into(),
        images: vec![],
        urgent: false,
        source: jcode_agent_runtime::SoftInterruptSource::PeerMessage,
        client_id: None,
    };
    crate::soft_interrupt_store::append(session, wake).unwrap();
}

/// The first attach of a fresh daemon to `session`. Its turns call the tool once.
async fn cold(home: IsolatedReloadRecoveryEnv, session: &str, host: bool) -> Turn {
    let file = home._home.path().join("cold.txt");
    let calls = Arc::default();
    let provider = GatedCall {
        rounds: 1,
        each: 1,
        calls: Arc::clone(&calls),
        file: file.clone(),
    };
    let fixture = SystemPromptSocketFixture::with_provider(Arc::new(provider), Arc::default());
    let (reader, writer, task) = attach(&fixture, &home, session, host).await;
    Turn {
        file,
        calls,
        reader,
        writer,
        task,
        _fixture: fixture,
        _home: home,
    }
}

/// `host`: this client says that it will route the session's approvals.
async fn attach(
    fixture: &SystemPromptSocketFixture,
    home: &IsolatedReloadRecoveryEnv,
    session: &str,
    host: bool,
) -> Side {
    let (task, stream) = fixture.connect();
    let (reader, mut writer) = stream.into_split();
    send(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path(),"supports_turn_identity":true,
            "target_session_id":session,"routes_tool_approvals":host}),
    )
    .await;
    (BufReader::new(reader), writer, task)
}

fn wake(session: &str) -> serde_json::Value {
    json!({"type":"notify_session","id":5,"session_id":session,"message":"wake"})
}

/// Read to the end of the turn of request `id`; a turn the daemon starts has 0.
async fn turn_end(reader: &mut BufReader<crate::transport::ReadHalf>, id: u64) {
    until(
        reader,
        |e| matches!(turn_payload(e.clone()), ServerEvent::Done { id: done } if done == id),
    )
    .await;
}

/// A2-2: the host read its history and has not sent its route.
#[tokio::test]
async fn a_queued_wake_asks_the_host_that_is_still_setting_up() {
    let _lock = crate::storage::lock_test_env();
    for allow in [false, true] {
        let home = IsolatedReloadRecoveryEnv::new();
        let session = saved_session();
        queue_wake(&session);
        let mut turn = cold(home, &session, true).await;
        let asked = tokio::time::timeout(Duration::from_secs(120), turn.asked()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(turn.runs(), 0, "ran before the host was asked");
        let request_id = asked.expect("the host is asked");
        send(&mut turn.writer, route(true)).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(turn.runs(), 0, "the route is no answer");
        turn.answer(&request_id, allow).await;
        turn_end(&mut turn.reader, 0).await;
        assert_eq!(turn.runs(), usize::from(allow));
        turn.task.abort();
    }
}

#[tokio::test]
async fn a_queued_wake_of_a_terminal_session_still_runs_unasked() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let session = saved_session();
    queue_wake(&session);
    let mut turn = cold(home, &session, false).await;
    turn_end(&mut turn.reader, 0).await;
    assert_eq!(turn.runs(), 1);
    turn.task.abort();
}

/// An earlier daemon had a host for this session, and a terminal attaches first.
#[tokio::test]
async fn a_queued_wake_after_a_restart_is_refused_until_the_host_or_a_person_is_back() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let session = saved_session();
    let hosts = crate::storage::jcode_dir().unwrap().join("approval-hosts");
    crate::storage::write_bytes(&hosts.join(&session), b"").unwrap();
    queue_wake(&session);
    let mut turn = cold(home, &session, false).await;
    turn_end(&mut turn.reader, 0).await;
    assert_eq!(turn.runs(), 0, "the host is not back yet");
    let typed = json!({"type":"message","id":8,"content":"go on"});
    send(&mut turn.writer, typed).await;
    turn_end(&mut turn.reader, 8).await;
    assert_eq!(turn.runs(), 1);
    turn.task.abort();
}

/// A2-2: nothing was asked yet, and no route will come.
#[tokio::test]
async fn a_host_lost_during_its_setup_refuses_until_a_person_types() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let session = saved_session();
    let mut turn = cold(home, &session, true).await;
    until(&mut turn.reader, |e| {
        matches!(e, ServerEvent::Done { id: 1 })
    })
    .await;
    let mut side = tui(&turn).await;
    tokio::io::AsyncWriteExt::shutdown(&mut turn.writer)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    send(&mut side.1, wake(&session)).await;
    turn_end(&mut side.0, 0).await;
    assert_eq!(turn.runs(), 0);
    let typed = json!({"type":"message","id":8,"content":"go on"});
    send(&mut side.1, typed).await;
    turn_end(&mut side.0, 8).await;
    assert_eq!(turn.runs(), 1);
    side.2.abort();
    turn.task.abort();
}

/// A2-2: Claude Code's own tools ask only through an approver bound at turn start.
#[tokio::test]
async fn a_queued_wake_binds_the_approver_of_a_host_that_is_still_setting_up() {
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
    let refused =
        json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":false});
    send(&mut writer, refused).await;
    until(&mut reader, |e| {
        matches!(e, ServerEvent::ToolApproval { .. })
    })
    .await;
    task.abort();
    let bindings = provider.bindings.lock().unwrap();
    assert!(bindings.iter().all(|bound| bound.approver.is_some()));
}

/// A2-3: the daemon dies after the host left with a question open, or while it
/// is open. The next daemon is this process; it has only what is on disk.
#[test]
fn a_daemon_restart_keeps_the_refusal_until_a_route_or_a_typed_prompt() {
    const CHILD: &str = "JCODE_LOST_APPROVAL_CHILD";
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    if let Some(report) = jcode_env::var_os(CHILD) {
        let open = jcode_env::var_os("JCODE_LOST_APPROVAL_OPEN").is_some();
        runtime().block_on(async {
            let (turn, _side) = if open {
                let mut turn = Turn::start(true, false).await;
                turn.asked().await;
                (turn, None)
            } else {
                let (turn, side) = marked().await;
                (turn, Some(side))
            };
            let session = session_id(&turn).await;
            queue_wake(&session);
            let home = turn._home._home.path().display();
            std::fs::write(report, format!("{home}\n{session}")).unwrap();
            // Killed: nothing cleans up.
            std::process::exit(0);
        });
    }
    let _lock = crate::storage::lock_test_env();
    let test = std::thread::current().name().unwrap().to_owned();
    let mut runs = vec![];
    for (open, typed) in [(false, true), (false, false), (true, true), (true, false)] {
        let home = IsolatedReloadRecoveryEnv::new();
        let report = home._home.path().join("report");
        let mut child = jcode_env::command(std::env::current_exe().unwrap());
        child
            .args([&test, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, &report)
            .env("TMPDIR", home._home.path());
        if open {
            child.env("JCODE_LOST_APPROVAL_OPEN", "1");
        }
        let child = child.output().unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        let report = std::fs::read_to_string(report).unwrap();
        let (dead_home, session) = report.split_once('\n').unwrap();
        crate::env::set_var("JCODE_HOME", dead_home);
        runs.push(runtime().block_on(async {
            let mut turn = cold(home, session, false).await;
            turn_end(&mut turn.reader, 0).await;
            let woken = turn.runs();
            if typed {
                let prompt = json!({"type":"message","id":8,"content":"go on"});
                send(&mut turn.writer, prompt).await;
                turn_end(&mut turn.reader, 8).await;
            } else {
                send(&mut turn.writer, route(true)).await;
                send(&mut turn.writer, wake(session)).await;
                let request_id = turn.asked().await;
                turn.answer(&request_id, true).await;
                turn_end(&mut turn.reader, 0).await;
            }
            turn.task.abort();
            (woken, turn.runs())
        }));
    }
    assert_eq!(runs, [(0, 1); 4], "(the wake, all)");
}

#[path = "tool_approvals_hosts.rs"]
mod hosts;
