// Purpose: Run an automatic follow-up through the real server and Claude Code runtime while the CLI does not answer `initialize`.
// Invariants: Only the CLI is a fake, reached through `MultiProvider`. Its stdin log decides what was delivered, and the 60 s limits pass on tokio's clock.
use super::parked_wait_hosts::{start_turn, terminal};
use super::*;
use crate::bus::{Bus, BusEvent};
use crate::provider::external::{
    CLAUDE_CODE_RUNTIME, instantiate_external_provider, register_external_provider,
    register_external_provider_fallible,
};
use jcode_provider_claude_code_runtime::ClaudeCodeProvider;

/// Launches of one request that has sent nothing: three of its session, then
/// one of a new session.
const ALL: usize = 4;

/// Puts back the runtime other tests registered, if any.
struct RestoreRuntime(Option<Arc<dyn Provider>>);

impl Drop for RestoreRuntime {
    fn drop(&mut self) {
        let previous = self.0.take();
        register_external_provider_fallible(CLAUDE_CODE_RUNTIME, move || previous.clone());
    }
}

struct FakeCli {
    root: tempfile::TempDir,
}

impl FakeCli {
    fn new() -> Arc<Self> {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../jcode-provider-claude-code-runtime/tests/fake_claude.py");
        let wrapper = root.path().join("claude");
        let text = format!(
            "#!/bin/sh\nFAKE_CLAUDE_STATE='{0}' FAKE_CLAUDE_LOG='{0}/argv.log' exec python3 '{1}' \"$@\"\n",
            root.path().display(),
            script.display()
        );
        std::fs::write(&wrapper, text).unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The fake picks its answer by a prompt's first word.
        let config = format!(
            "[features]\nmessage_timestamps = false\n[provider.claude_code]\nbinary = '{}'\n",
            wrapper.display()
        );
        let path = crate::storage::jcode_dir().unwrap().join("config.toml");
        std::fs::write(path, config).unwrap();
        crate::config::Config::invalidate_cache();
        crate::env::set_var("JCODE_ACTIVE_PROVIDER", "claude-code");
        Arc::new(Self { root })
    }

    /// The provider a daemon has, with the real runtime behind it.
    fn provider() -> Arc<dyn Provider> {
        register_external_provider(CLAUDE_CODE_RUNTIME, || Arc::new(ClaudeCodeProvider::new()));
        let provider = crate::provider::MultiProvider::new_fast();
        provider.set_model("claude-code:claude-haiku-4-5").unwrap();
        Arc::new(provider)
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.root.path().join(file)).unwrap_or_default()
    }

    /// The process and text of every prompt the CLI read.
    fn prompts(&self) -> Vec<(i32, String)> {
        let log = self.read("argv.log.stdin");
        let rows = log.lines().map(|row| serde_json::from_str(row).unwrap());
        rows.filter(|row: &serde_json::Value| row["message"]["type"] == "user")
            .map(|row| {
                let pid = row["pid"].as_i64().unwrap() as i32;
                (pid, row["message"]["message"].to_string())
            })
            .collect()
    }

    /// How many prompts carried `text`.
    fn delivered(&self, text: &str) -> usize {
        let prompts = self.prompts();
        prompts
            .iter()
            .filter(|(_, sent)| sent.contains(text))
            .count()
    }

    /// The next `launches` launches read `initialize` and never answer it.
    fn hang(&self, launches: usize) {
        let file = self.root.path().join("hang-initialize");
        std::fs::write(file, launches.to_string()).unwrap();
    }

    async fn hung(&self, nth: usize) {
        let started = std::time::Instant::now();
        while self.read("hung").lines().count() < nth {
            assert!(started.elapsed() < Duration::from_secs(120), "launch {nth}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    /// Pass the 60 s limit of each hung launch.
    async fn time_out(&self, launches: usize) {
        for nth in 1..=launches {
            self.hung(nth).await;
            skip(61).await;
        }
    }
}

async fn skip(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
}

/// 200 s for a retry, slow enough that one more launch can answer in time.
async fn time_for_a_retry() {
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        skip(5).await;
    }
}

/// A daemon in real time whose clock can be moved.
fn clocked_daemon<T: Send + 'static, F: std::future::Future<Output = T>>(
    body: impl FnOnce(Server) -> F + Send + 'static,
) -> T {
    let _runtime = RestoreRuntime(instantiate_external_provider(CLAUDE_CODE_RUNTIME));
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move { body(Server::new(FakeCli::provider())).await })
    })
    .join()
    .expect("daemon fixture panicked")
}

fn done(event: &ServerEvent) -> bool {
    matches!(event, ServerEvent::Done { id: 0 })
}

/// A session with a Claude session of its own, whose process is gone.
async fn idle(server: &Server, cli: &FakeCli, id: &str) -> Client {
    let mut client = terminal(server, id).await;
    start_turn(server, id, "text first request").await;
    client.until(done).await;
    let (pid, _) = cli.prompts()[0];
    jcode_sys::kill(pid, libc::SIGKILL).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    client
}

/// Read `client` while `body` runs. Every error it was told, with the marks a
/// client decides by.
async fn told<T>(
    client: &mut Client,
    body: impl std::future::Future<Output = T>,
) -> (T, Vec<(String, Option<u64>, bool)>) {
    let errors = StdMutex::new(Vec::new());
    let read = client.until(|event| {
        if let ServerEvent::Error {
            message,
            retry_after_secs,
            server_resumes,
            ..
        } = event
        {
            let error = (message.clone(), *retry_after_secs, *server_resumes);
            errors.lock().unwrap().push(error);
        }
        if let ServerEvent::TurnStopped { message, .. } = event {
            errors.lock().unwrap().push((message.clone(), None, false));
        }
        false
    });
    let value = tokio::select! {
        _ = read => unreachable!("reads on"),
        value = body => value,
    };
    (value, errors.into_inner().unwrap())
}

async fn status(server: &Server, id: &str) -> String {
    server.swarm_state.members.read().await[id].status.clone()
}

/// Deliver every wake Claude Code sends for `id`, as the bus monitor does, and
/// note it in `delivered`.
async fn deliver_wakes(
    server: &Server,
    id: &str,
    bus: &mut tokio::sync::broadcast::Receiver<BusEvent>,
    delivered: &StdMutex<Vec<String>>,
) {
    loop {
        let Ok(BusEvent::ProviderTurnStarted(event)) = bus.recv().await else {
            continue;
        };
        if event.session_id != id {
            continue;
        }
        delivered.lock().unwrap().push(event.message.clone());
        crate::server::background_tasks::dispatch_provider_turn_started(
            &event,
            &server.sessions,
            &server.soft_interrupt_queues,
            context(server),
        )
        .await;
    }
}

/// As T3 saw it: the CLI dies in its own follow-up, both launches that should
/// go on time out, and a second wake waits meanwhile. The turn itself goes on,
/// once, with no error, and the second wake runs nothing. Returns the reply
/// the session file has.
fn goes_on_once_beside_a_waiting_wake(command: &'static str) -> String {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let (fake, session) = (cli.clone(), id.clone());
    let (wakes, status, errors) = clocked_daemon(move |server| async move {
        let mut bus = Bus::global().subscribe();
        let mut client = terminal(&server, &id).await;
        let wakes = StdMutex::new(Vec::new());
        let agent = server.sessions.read().await[&id].clone();
        let provider = agent.lock().await.provider_handle();
        let run = async {
            // Its launch answers; the ones after its death do not.
            start_turn(&server, &id, command).await;
            while fake.prompts().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            fake.hang(2);
            // It dies once the first wake's turn took the follow-up up.
            let taken = |wakes: &Vec<String>| {
                wakes
                    .first()
                    .is_some_and(|wake| provider.is_stale_wake(wake))
            };
            while !taken(&wakes.lock().unwrap()) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            std::fs::write(fake.root.path().join("exit"), "").unwrap();
            fake.time_out(2).await;
            time_for_a_retry().await;
        };
        let ((), errors) = told(&mut client, async {
            tokio::select! {
                () = run => {}
                () = deliver_wakes(&server, &id, &mut bus, &wakes) => {}
            }
        })
        .await;
        let wakes = wakes.lock().unwrap().len();
        (wakes, status(&server, &id).await, errors)
    });
    let sent = cli.prompts();
    assert_eq!(errors, [], "{sent:?}");
    assert_eq!(wakes, 2, "the second wake waited");
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(cli.delivered(command), 1, "{sent:?}");
    assert_eq!(cli.delivered("its notification is above"), 1, "{sent:?}");
    assert_eq!(status, "ready");
    let saved = Session::load(&session).unwrap();
    let reply = saved.messages.last().unwrap();
    assert_eq!(reply.role, Role::Assistant);
    let text = reply.content.iter().find_map(|block| match block {
        ContentBlock::Text { text, .. } => Some(text.clone()),
        _ => None,
    });
    text.unwrap()
}

#[test]
fn a_dead_follow_up_goes_on_once_beside_a_waiting_wake() {
    let reply = goes_on_once_beside_a_waiting_wake("selfexit quiet gated");
    assert_eq!(reply, "unknown command A");
}

/// It had said something, but used no tool. What it said is saved too.
#[test]
fn a_follow_up_that_died_after_text_goes_on_once_beside_a_waiting_wake() {
    let reply = goes_on_once_beside_a_waiting_wake("selfexit gated");
    assert_eq!(reply, "continued\n\nunknown command A");
}

/// The reported failure. Both launches time out before the follow-up is
/// written, and the CLI works again right after. Nothing read the follow-up,
/// so its turn runs it, once, and reports no error.
#[test]
fn a_follow_up_no_launch_read_is_delivered_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    let (status, errors) = clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &id).await;
        fake.hang(2);
        let ((), errors) = told(&mut client, async {
            start_turn(&server, &id, "text the delegate ended").await;
            fake.hung(2).await;
            assert_eq!(fake.delivered("the delegate ended"), 0, "read too early");
            fake.time_out(2).await;
            time_for_a_retry().await;
        })
        .await;
        (status(&server, &id).await, errors)
    });
    assert_eq!(cli.delivered("the delegate ended"), 1, "session {status}");
    assert_eq!((errors, status.as_str()), (vec![], "ready"));
}

/// A CLI that never answers ends the turn with one error. The follow-up stays
/// in the conversation: the next turn, whoever starts it, carries it, once.
#[test]
fn the_next_turn_carries_a_follow_up_no_launch_read() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    let (before, status) = clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &id).await;
        fake.hang(ALL);
        told(&mut client, async {
            start_turn(&server, &id, "text the delegate ended").await;
            fake.time_out(ALL).await;
            time_for_a_retry().await;
        })
        .await;
        let failed = (fake.prompts().len(), status(&server, &id).await);
        start_turn(&server, &id, "text another one ended").await;
        client.until(done).await;
        failed
    });
    assert_eq!((before, status.as_str()), (1, "failed"));
    let sent = cli.prompts();
    assert_eq!(cli.delivered("the delegate ended"), 1, "{sent:?}");
    assert_eq!(cli.delivered("another one ended"), 1, "{sent:?}");
}

/// The CLI read the follow-up and died. It may have acted, so timing out both
/// restarts, with the same error, must never send it again.
#[test]
fn a_follow_up_the_cli_read_is_not_sent_again() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    let errors = clocked_daemon(move |server| async move {
        let mut client = terminal(&server, &id).await;
        start_turn(&server, &id, "text first request").await;
        client.until(done).await;
        fake.hang(2);
        let run = async {
            start_turn(&server, &id, "crash the delegate ended").await;
            fake.time_out(2).await;
            time_for_a_retry().await;
        };
        told(&mut client, run).await.1
    });
    assert_eq!(cli.delivered("the delegate ended"), 1);
    assert!(!errors.is_empty(), "the user is told");
}

/// The CLI died with a session nothing can resume, and a new one went on. The
/// session file names the new one, for the next daemon.
#[test]
fn the_session_that_went_on_is_saved() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let session = id.clone();
    clocked_daemon(move |server| async move {
        let mut client = terminal(&server, &id).await;
        for prompt in ["text first request", "crash queued forget its session"] {
            start_turn(&server, &id, prompt).await;
            client.until(done).await;
        }
    });
    let launches = cli.read("argv.log");
    let opened = launches.rsplit("--session-id=").next().unwrap();
    let opened = opened.split('"').next().unwrap();
    // Without the probe that asks for the models.
    let opens = |launch: &&str| launch.contains("--session-id=") || launch.contains("--resume=");
    assert_eq!(launches.lines().filter(opens).count(), 3, "{launches}");
    let saved = Session::load(&session).unwrap().provider_session_id;
    assert_eq!(saved.unwrap().split('@').next(), Some(opened));
}

/// The daemon restarts while a limited follow-up waits, and the CLI has lost its
/// session. The wait goes on in a new session, once.
#[test]
fn a_restored_follow_up_goes_on_when_its_session_is_gone() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let session = id.clone();
    clocked_daemon(move |server| async move {
        let mut bus = Bus::global().subscribe();
        let (mut client, wakes) = (terminal(&server, &session).await, StdMutex::default());
        start_turn(&server, &session, "selflimit").await;
        tokio::select! {
            _ = client.until(parked) => {}
            () = deliver_wakes(&server, &session, &mut bus, &wakes) => {}
        }
    });
    overdue(&id, 1);
    std::fs::remove_file(cli.root.path().join("sessions.json")).unwrap();
    clocked_daemon(move |server| async move {
        let mut client = terminal(&server, &id).await;
        told(&mut client, time_for_a_retry()).await;
    });
    let sent = cli.prompts();
    assert_eq!(cli.delivered("selflimit"), sent.len(), "{sent:?}");
    assert_eq!(cli.delivered("was replaced by this new one"), 1, "{sent:?}");
}

/// Stopped by the user while it launches, a follow-up is not run later.
#[test]
fn a_stopped_follow_up_is_not_sent() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &id).await;
        fake.hang(1);
        start_turn(&server, &id, "text the delegate ended").await;
        fake.hung(1).await;
        client
            .send(&json!({"type":"cancel","id":2}).to_string())
            .await;
        told(&mut client, async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            fake.time_out(1).await;
            time_for_a_retry().await;
        })
        .await;
    });
    assert_eq!(cli.delivered("the delegate ended"), 0);
}

/// The failed follow-up leaves its session `failed`. Nobody stopped it, so a
/// worker report that arrives then runs there.
#[test]
fn a_worker_report_after_the_failure_reaches_the_session() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    let (status, queued) = clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &id).await;
        fake.hang(ALL);
        let run = async {
            start_turn(&server, &id, "text the delegate ended").await;
            fake.time_out(ALL).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let status = status(&server, &id).await;
            let report = crate::bus::SwarmWorkerReported {
                session_id: id.clone(),
                worker_session_id: "worker".into(),
                notification: "text the worker reported".into(),
            };
            crate::server::background_tasks::dispatch_swarm_worker_report(
                &report,
                &server.sessions,
                &server.soft_interrupt_queues,
                context(&server),
            )
            .await;
            tokio::time::sleep(Duration::from_secs(5)).await;
            let agent = server.sessions.read().await[&id].clone();
            let queued = agent
                .lock()
                .await
                .soft_interrupt_queue()
                .lock()
                .unwrap()
                .len();
            (status, queued)
        };
        told(&mut client, run).await.0
    });
    let delivered = cli.delivered("the worker reported");
    assert_eq!(
        (delivered, queued),
        (1, 0),
        "(delivered, queued), session {status}"
    );
}

#[path = "changed_model.rs"]
mod changed_model;
#[path = "restored_change.rs"]
mod restored_change;
