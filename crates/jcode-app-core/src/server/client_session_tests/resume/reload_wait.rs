// Purpose: Prove a task that ends while a reload waits for it is answered once, by the next daemon or by a headless worker.
// Invariants: Each test runs alone in a child process, because a reload takes every live task of the process.
use super::*;

/// Attach a host to a daemon that reloads, and waits for a task that ends.
fn reload_that_waits(cli: &Arc<Cli>, id: &str) -> Heard {
    attach_while(cli, id, reload_wait(id.to_string()))
}

async fn reload_wait(session: String) {
    pass(Duration::from_secs(5)).await;
    let tasks = crate::background::global();
    let work = |output: std::path::PathBuf| async move {
        tokio::time::sleep(Duration::from_secs(2)).await;
        std::fs::write(output, TASK)?;
        Ok(crate::background::TaskResult::completed(Some(0)))
    };
    tasks
        .spawn_with_notify("bash", None, &session, true, true, work)
        .await;
    assert_eq!(tasks.abort_live_tasks_for_reload().await, 0);
}

/// R3A-1: a task ends while the reload waits for it, with a host attached. Only
/// the next daemon asks the host.
#[test]
fn a_host_is_asked_once_for_a_reload_completion_of_the_wait() {
    if !alone("reload_wait::a_host_is_asked_once_for_a_reload_completion_of_the_wait") {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _external = jcode_env::EnvVarGuard::set("JCODE_WAKE_MODE", "external");
    let cli = Cli::new("");
    let id = idle_session();
    let shown = |wakes| Heard { notices: 1, wakes };
    assert_eq!(reload_that_waits(&cli, &id), shown(0));
    assert_eq!(attach(&cli, &id), shown(1));
    assert_eq!(attach(&cli, &id), Heard::default());
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
}

/// R3A-1: the same, and the record cannot take the task. The next daemon will
/// not know of it, so the old one asks.
#[test]
fn a_host_is_asked_at_once_for_a_reload_completion_the_record_cannot_take() {
    if !alone("reload_wait::a_host_is_asked_at_once_for_a_reload_completion_the_record_cannot_take")
    {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _external = jcode_env::EnvVarGuard::set("JCODE_WAKE_MODE", "external");
    let cli = Cli::new("");
    let id = idle_session();
    std::fs::create_dir_all(record()).unwrap();
    assert_eq!(reload_that_waits(&cli, &id).wakes, 1);
    assert_eq!(attach(&cli, &id), Heard::default());
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
}

/// The reload ends the old daemon, and with it a wake turn that has no answer
/// yet. So it starts none, unless the record cannot take the task.
#[test]
fn a_reload_completion_of_the_wait_is_answered_by_the_next_daemon() {
    if !alone("reload_wait::a_reload_completion_of_the_wait_is_answered_by_the_next_daemon") {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("G");
    let id = idle_session();
    reload_that_waits(&cli, &id);
    cli.gate.add_permits(1);
    for _ in 0..2 {
        attach(&cli, &id);
        let saved = Session::load(&id).unwrap();
        assert_eq!(saved.messages.last().unwrap().role, Role::Assistant);
        assert_eq!(cli.sent().len(), 2, "one turn: {:?}", cli.sent());
    }
    let (cli, id) = (Cli::new(""), idle_session());
    std::fs::create_dir_all(record()).unwrap();
    reload_that_waits(&cli, &id);
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
}

/// No client hands the record to a headless worker, so the old daemon wakes it.
/// The reload cuts that turn off, and the next daemon continues it.
#[test]
fn a_headless_worker_answers_a_reload_completion_of_the_wait() {
    if !alone("reload_wait::a_headless_worker_answers_a_reload_completion_of_the_wait") {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (Cli::new("G"), idle_session());
    let session = id.clone();
    daemon(&cli, move |server| async move {
        let registry = Registry::new(server.provider.clone()).await;
        let saved = Session::load(&session).unwrap();
        let agent = Agent::new_with_session(server.provider.clone(), registry, saved, None);
        let agent = Arc::new(Mutex::new(agent));
        let mut sessions = server.sessions.write_for_test().await;
        sessions.insert(session.clone(), agent);
        drop(sessions);
        let mut worker = member(&session, mpsc::unbounded_channel().0);
        worker.is_headless = true;
        (worker.swarm_id, worker.swarm_enabled) = (Some("swarm".into()), true);
        let members = &server.swarm_state.members;
        let roster = std::slice::from_ref(&worker);
        crate::server::persist_swarm_state_snapshot("swarm", None, None, roster);
        members.write().await.insert(session.clone(), worker);
        let reload = async {
            reload_wait(session.clone()).await;
            pass(Duration::from_secs(60)).await;
        };
        tokio::select! {
            () = monitor(&server, &session, Bus::global().subscribe()) => {}
            () = reload => {}
        }
    });
    let role = || {
        let saved = Session::load(&id).unwrap();
        saved.messages.last().unwrap().role.clone()
    };
    assert_eq!((runs(&cli, TASK), role()), (1, Role::User), "cut off");
    for _ in 0..2 {
        daemon(&cli.restarted(), |server| async move {
            server.recover_headless_sessions_on_startup().await;
            pass(DAY / 2).await;
        });
        assert_eq!(cli.sent().len(), 2, "one turn: {:?}", cli.sent());
        assert_eq!(role(), Role::Assistant);
    }
}
