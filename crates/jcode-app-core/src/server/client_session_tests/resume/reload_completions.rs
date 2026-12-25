// Purpose: Prove a task that finished during a reload wakes its session once when the reload record cannot be written, the daemon is killed, a turn runs or a host starts the turns.
// Invariants: A test that changes the wake mode or closes the folder of the background tasks runs alone in a child process.
use super::*;
use crate::bus::{Bus, BusEvent};
use futures::FutureExt;

const TASK: &str = "tests pass";
const OTHER: &str = "session_of_another_host";

/// Run the calling test in a process of its own. True in that process.
fn alone(test: &str) -> bool {
    const CHILD: &str = "JCODE_RELOAD_COMPLETION_CHILD";
    if jcode_env::var_os(CHILD).is_some() {
        return true;
    }
    let temp = tempfile::tempdir().unwrap();
    let (_, module) = module_path!().split_once("::").unwrap();
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::{test}"), "--nocapture"])
        .env(CHILD, "1")
        .env("TMPDIR", temp.path())
        .output()
        .unwrap();
    let told = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && told.contains("1 passed"),
        "{told}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn record() -> std::path::PathBuf {
    crate::todo::store::background_task_dir().join("reload-pending-completions.json")
}

/// Another session waits in the record too, so it is rewritten and not deleted.
fn keep_with_another(id: &str) {
    crate::storage::write_json(&record(), &[finished(id), finished(OTHER)]).unwrap();
}

/// The sessions in the record, each with whether its task still wakes.
fn recorded() -> Vec<(String, bool)> {
    let entries: Vec<crate::bus::BackgroundTaskCompleted> =
        crate::storage::read_json(&record()).unwrap();
    let entries = entries.into_iter();
    entries.map(|task| (task.session_id, task.wake)).collect()
}

/// While this lives the record can be read and not written, as on a full disk.
#[cfg(unix)]
struct Unwritable;

#[cfg(unix)]
impl Unwritable {
    fn mode(mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let folder = crate::todo::store::background_task_dir();
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn new() -> Self {
        Self::mode(0o555);
        assert!(crate::storage::write_json(&record(), &0).is_err());
        Self
    }
}

#[cfg(unix)]
impl Drop for Unwritable {
    fn drop(&mut self) {
        Self::mode(0o755);
    }
}

/// What the client of one daemon heard of the task.
#[derive(Debug, Default, PartialEq)]
struct Heard {
    notices: usize,
    wakes: usize,
}

/// Attach to a new daemon for half a day. The client answers each wake as a
/// host does, with a prompt. Bus events go where the daemon's monitor sends them.
fn attach(cli: &Arc<Cli>, id: &str) -> Heard {
    attach_while(cli, id, async {})
}

/// [`attach`], with `also` running next to the daemon.
fn attach_while(
    cli: &Arc<Cli>,
    id: &str,
    also: impl std::future::Future<Output = ()> + Send + 'static,
) -> Heard {
    let id = id.to_string();
    daemon(&cli.restarted(), move |server| async move {
        let mut bus = Bus::global().subscribe();
        let mut client = Client::connect(&server, &id, &[]).await;
        let monitor = async {
            loop {
                if let Ok(BusEvent::BackgroundTaskCompleted(task)) = bus.recv().await
                    && task.session_id == id
                {
                    crate::server::background_tasks::dispatch_background_task_completion(
                        &task,
                        &server.sessions,
                        &server.soft_interrupt_queues,
                        &server.swarm_state.members,
                        &server.swarm_state.swarms_by_id,
                        &server.event_history,
                        &server.event_counter,
                        &server.swarm_event_tx,
                    )
                    .await;
                }
            }
        };
        let heard = StdMutex::new(Heard::default());
        let host = async {
            loop {
                let asked = StdMutex::new(String::new());
                let wake = |event: &ServerEvent| match event {
                    ServerEvent::Notification { message, .. } if message.contains(TASK) => {
                        heard.lock().unwrap().notices += 1;
                        false
                    }
                    ServerEvent::WakeRequested { notification, .. } => {
                        heard.lock().unwrap().wakes += 1;
                        asked.lock().unwrap().clone_from(notification);
                        true
                    }
                    _ => false,
                };
                client.until(wake).await;
                let content = asked.into_inner().unwrap();
                let prompt = json!({"type":"message","id":7,"content":content});
                client.send(&prompt.to_string()).await;
            }
        };
        tokio::select! {
            () = monitor => {}
            () = host => {}
            _ = futures::future::join(also, tokio::time::sleep(DAY / 2)) => {}
        }
        heard.into_inner().unwrap()
    })
}

/// R3A-1: the record cannot be written while the host attaches, then it can.
#[cfg(unix)]
#[test]
fn a_host_is_woken_once_when_the_reload_record_cannot_be_written() {
    if jcode_sys::geteuid() == 0
        || !alone("a_host_is_woken_once_when_the_reload_record_cannot_be_written")
    {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _external = jcode_env::EnvVarGuard::set("JCODE_WAKE_MODE", "external");
    let cli = Cli::new("");
    let id = idle_session();
    keep_with_another(&id);
    let closed = Unwritable::new();
    let mut heard = vec![attach(&cli, &id)];
    drop(closed);
    heard.extend([attach(&cli, &id), attach(&cli, &id)]);
    assert_eq!(runs(&cli, TASK), 1, "{heard:?}, {:?}", cli.sent());
    assert_eq!(heard.iter().map(|heard| heard.wakes).sum::<usize>(), 1);
    assert_eq!(heard[2], Heard::default(), "it has left the record");
    assert_eq!(recorded(), [(OTHER.to_string(), true)]);
}

/// R3A-1: the daemon dies after the record gave up the wake and before the host
/// was asked. The host is told of the task, and is never asked a second time.
#[test]
fn a_kill_before_the_host_was_asked_still_shows_the_task() {
    if !alone("a_kill_before_the_host_was_asked_still_shows_the_task") {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _external = jcode_env::EnvVarGuard::set("JCODE_WAKE_MODE", "external");
    let cli = Cli::new("");
    let id = idle_session();
    keep_with_another(&id);
    let session = id.clone();
    daemon(&cli, move |_| async move {
        let sending = Arc::new(tokio::sync::Notify::new());
        let reached = sending.clone();
        let hand_over =
            crate::background::global().hand_over_reload_completions(&session, true, move |_| {
                reached.notify_one();
                std::future::pending().boxed()
            });
        tokio::select! {
            _ = hand_over => panic!("the send never ends"),
            () = sending.notified() => {}
        }
    });
    let other = (OTHER.to_string(), true);
    assert_eq!(recorded(), [(id.clone(), false), other.clone()]);
    let told = Heard {
        notices: 1,
        wakes: 0,
    };
    assert_eq!(attach(&cli, &id), told);
    assert_eq!(attach(&cli, &id), Heard::default());
    assert_eq!(recorded(), [other]);
    assert_eq!(cli.sent().len(), 0);
}

/// R3A-1: a wake no client could be asked for was not sent, so it is kept.
#[test]
fn a_wake_that_reached_no_client_stays_in_the_record() {
    if !alone("a_wake_that_reached_no_client_stays_in_the_record") {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _external = jcode_env::EnvVarGuard::set("JCODE_WAKE_MODE", "external");
    let cli = Cli::new("");
    let id = idle_session();
    keep_with_another(&id);
    let session = id.clone();
    daemon(&cli, move |server| async move {
        let members = Arc::clone(&server.swarm_state.members);
        let handed_over =
            crate::background::global().hand_over_reload_completions(&session, true, move |task| {
                let (session, members) = (task.session_id.clone(), Arc::clone(&members));
                async move {
                    crate::server::background_tasks::wake_attached_host(
                        &session, "test", TASK, &members,
                    )
                    .await
                }
                .boxed()
            });
        assert!(handed_over.await.is_empty(), "no client is attached");
    });
    assert_eq!(recorded().len(), 2);
    assert!(recorded().contains(&(id.clone(), true)));
    let told = Heard {
        notices: 1,
        wakes: 1,
    };
    assert_eq!(attach(&cli, &id), told);
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
}

/// R3A-3: the queue file has the wake, and only the record cannot be rewritten.
#[cfg(unix)]
#[test]
fn a_saved_wake_starts_when_only_the_reload_record_cannot_be_rewritten() {
    if jcode_sys::geteuid() == 0
        || !alone("a_saved_wake_starts_when_only_the_reload_record_cannot_be_rewritten")
    {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    keep_with_another(&id);
    let closed = Unwritable::new();
    let heard = attach(&cli, &id);
    drop(closed);
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
    assert_eq!(heard.notices, 1);
    assert_eq!(recorded().len(), 2, "the record still holds it");
    attach(&cli, &id);
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
    assert_eq!(recorded(), [(OTHER.to_string(), true)]);
    assert!(!store_of(&id).exists());
}

/// The queue file has the wake, and the daemon dies before the record is
/// rewritten. Its agent is held, so the wake cannot start before the kill.
#[cfg(unix)]
#[test]
fn a_kill_between_the_queue_write_and_the_record_rewrite_wakes_once() {
    if jcode_sys::geteuid() == 0
        || !alone("a_kill_between_the_queue_write_and_the_record_rewrite_wakes_once")
    {
        return;
    }
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    let session = id.clone();
    // The dying daemon still ends the write it began, so the record stays
    // closed until the daemon is gone.
    let closed = daemon(&cli, move |server| async move {
        let mut first = Client::connect(&server, &session, &[]).await;
        first.until(attached).await;
        let agent = server.sessions.read().await[&session].clone();
        let _held = agent.lock().await;
        keep_with_another(&session);
        let closed = Unwritable::new();
        let mut second = Client::connect(&server, &session, &[]).await;
        second.until(attached).await;
        let queued = async {
            while !store_of(&session).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(DAY, queued).await.expect("queued");
        closed
    });
    drop(closed);
    assert_eq!(recorded().len(), 2, "killed before the rewrite");
    assert_eq!(cli.sent().len(), 0, "killed before the wake");
    for _ in 0..2 {
        attach(&cli, &id);
        assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
        assert_eq!(recorded(), [(OTHER.to_string(), true)]);
        assert!(!store_of(&id).exists());
    }
}

/// R3A-4: the turn waits in its first request when the completion is handed
/// over, and reads it after the tool call of that request.
#[test]
fn a_reload_completion_joins_the_turn_that_is_running() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("G");
    let id = idle_session();
    let (session, asks) = (id.clone(), cli.clone());
    daemon(&cli, move |server| async move {
        let mut first = Client::connect(&server, &session, &[]).await;
        first.until(attached).await;
        let (deploy, swarm) = ("deploy the release", context(&server));
        assert!(run_live_turn_if_idle(&session, deploy, None, &server.sessions, swarm).await);
        asked(&asks, 1).await;
        keep_for_reload(finished(&session));
        let mut second = Client::connect(&server, &session, &[]).await;
        second.until(attached).await;
        pass(Duration::from_secs(60)).await;
        asks.gate.add_permits(1);
        pass(Duration::from_secs(60)).await;
    });
    for _ in 0..2 {
        assert_eq!(cli.sent().len(), 2, "one turn: {:?}", cli.sent());
        assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
        assert!(!store_of(&id).exists());
        restart(&cli, &id, DAY / 2);
    }
}

/// A task that ended while the old daemon waited for it is in the record, and
/// that daemon woke the session for it too.
#[test]
fn a_reload_completion_the_old_daemon_ran_does_not_wake_again() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    let session = id.clone();
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        pass(Duration::from_secs(5)).await;
        dispatch(&server, &session).await;
        pass(Duration::from_secs(60)).await;
    });
    assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
    keep_for_reload(finished(&id));
    for _ in 0..2 {
        restart(&cli, &id, DAY / 2);
        assert_eq!(runs(&cli, TASK), 1, "{:?}", cli.sent());
        assert!(!store_of(&id).exists());
    }
}

/// T3 closed the session, so the old daemon posted the completion to its
/// thread, which starts the turn. The reload record held the same completion.
#[cfg(unix)]
#[test]
fn a_reload_completion_posted_to_a_t3_thread_does_not_wake_again() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    keep_for_reload(finished(&id));
    let stub = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(stub.path(), "cat > /dev/null\n").unwrap();
    let entry = stub.path().display().to_string();
    let env = HashMap::from([
        ("T3CODE_THREAD_ID".to_string(), "thread-closed".to_string()),
        ("T3_ACP_MCP_NODE".to_string(), "/bin/sh".to_string()),
        ("T3_ACP_MCP_ENTRYPOINT".to_string(), entry),
    ]);
    crate::session_env::record_t3_host_env(&id, &env);
    let session = id.clone();
    daemon(&cli, move |server| async move {
        dispatch(&server, &session).await;
        let post = crate::server::background_tasks::DETACHED_T3_POSTS
            .lock()
            .unwrap()
            .remove(&session);
        post.expect("a post").await.unwrap();
    });
    crate::session_env::record_t3_host_env(&id, &HashMap::new());
    let shown = Heard {
        notices: 1,
        wakes: 0,
    };
    assert_eq!(attach(&cli, &id), shown);
    assert_eq!(attach(&cli, &id), Heard::default());
    assert_eq!(runs(&cli, TASK), 0, "{:?}", cli.sent());
}

/// Dispatch the completion as the daemon's monitor does.
async fn dispatch(server: &Server, id: &str) {
    crate::server::background_tasks::dispatch_background_task_completion(
        &finished(id),
        &server.sessions,
        &server.soft_interrupt_queues,
        &server.swarm_state.members,
        &server.swarm_state.swarms_by_id,
        &server.event_history,
        &server.event_counter,
        &server.swarm_event_tx,
    )
    .await;
}

/// Attach a host to a daemon that reloads, and waits for a task that ends.
fn reload_that_waits(cli: &Arc<Cli>, id: &str) -> Heard {
    let session = id.to_string();
    attach_while(cli, id, async move {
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
    })
}

/// R3A-1: a task ends while the reload waits for it, with a host attached. Only
/// the next daemon asks the host.
#[test]
fn a_host_is_asked_once_for_a_reload_completion_of_the_wait() {
    if !alone("a_host_is_asked_once_for_a_reload_completion_of_the_wait") {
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
    if !alone("a_host_is_asked_at_once_for_a_reload_completion_the_record_cannot_take") {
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
