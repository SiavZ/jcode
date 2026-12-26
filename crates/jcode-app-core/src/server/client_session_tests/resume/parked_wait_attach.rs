// Purpose: Prove an attach always resumes or reports a parked wait, and never resends a turn whose tool had started.
// Invariants: Attaches that race the client's member run on real threads and real time.
use super::*;

/// A stored session whose last turn stopped right after a tool.
fn stopped_on_a_tool() -> String {
    let mut session = Session::load(&idle_session()).unwrap();
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "old".into(),
            name: "bash".into(),
            input: json!({}),
            thought_signature: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "old".into(),
            content: "deployed".into(),
            is_error: None,
        }],
    );
    session.save().unwrap();
    session.id
}

/// Park a turn that `waits` this many times, then die.
fn park_in(cli: &Arc<Cli>, id: String, waits: usize) -> String {
    daemon(cli, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        let swarm = context(&server);
        assert!(run_live_turn_if_idle(&id, "deploy", None, &server.sessions, swarm).await);
        for _ in 0..waits {
            client.until(parked).await;
        }
        id
    })
}

/// The record as a daemon from before the tool mark wrote it.
fn unmarked(id: &str) {
    let bytes = std::fs::read(record(id)).unwrap();
    let mut state: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    state.as_object_mut().unwrap().remove("ran_tools");
    crate::storage::write_json(&record(id), &state).unwrap();
}

/// F1: a tool still running at the limit is not stored, yet it may have acted.
/// The mark holds through a second wait of the same turn.
#[test]
fn b8d2_1a_running_tool_then_limit() {
    for (script, waits) in [("R", 1), ("RL", 2)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new(script);
        let id = park_in(&cli, idle_session(), waits);
        assert_eq!(cli.sent().len(), waits);
        let told = reattach(&cli, &id);
        assert_eq!(
            cli.sent().len(),
            waits,
            "{script}: the prompt went out again"
        );
        assert_eq!(told, [NOT_CONTINUED], "{script}");
    }
}

/// F4: an earlier turn's tool does not count against a turn that did nothing,
/// but a record without the mark keeps the transcript check.
#[test]
fn b8d2_1d_over_refusal() {
    for old in [false, true] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        let id = park_in(&cli, stopped_on_a_tool(), 1);
        if old {
            unmarked(&id);
        }
        let told = reattach(&cli, &id);
        assert_eq!(cli.sent().len(), if old { 1 } else { 2 }, "old={old}");
        assert_eq!(told.len(), usize::from(old), "old={old}");
    }
}

/// F3: an account switch resumes a restored wait early, but never in its margin.
#[test]
fn b8d2_5c_account_switch_inside_the_margin() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park(&cli, "deploy the release");
    let after = daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(parked).await;
        let start = tokio::time::Instant::now();
        let agent = server.sessions.read().await.get(&id).unwrap().clone();
        usage_limit_resume::resume_after_account_change(&*agent.lock().await, "claude-code", None);
        client
            .until(|event| matches!(event, ServerEvent::TextDelta { .. }))
            .await;
        start.elapsed()
    });
    assert!(after >= Duration::from_secs(59), "retried after {after:?}");
    assert!(after < RESET / 2, "the switch was ignored: {after:?}");
    assert_eq!(cli.sent().len(), 2);
}

/// A client that leaves at any point of its attach does not keep the next one out.
#[test]
fn session_can_be_attached_again_after_a_client_left_at_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let id = idle_session();
    let owned = daemon(&Cli::new(""), move |server| async move {
        let mut owned = Vec::new();
        for read in 0..5 {
            let mut client = Client::connect(&server, &id, &[]).await;
            for _ in 0..read {
                client.until(|_| true).await;
            }
            drop((client.reader, client.writer));
            // A daemon that cannot write its reply ends with that error.
            client.served.await.unwrap().ok();
            pass(Duration::from_millis(100)).await;
            if server.sessions.reserve(&id).await.ensure_vacant().is_err() {
                owned.push(read);
            }
            pass(Duration::from_secs(10)).await;
        }
        owned
    });
    assert_eq!(owned, [0; 0], "events read before leaving");
}

/// The daemon answered the parked turn itself, so a later client is not
/// offered its continuation. One it refused to resend stays on offer.
#[test]
fn restored_turn_is_not_offered_to_a_later_client() {
    use crate::server::reload_recovery as store;
    for (script, offered) in [("L", false), ("N", true)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new(script);
        let id = park(&cli, "deploy the release");
        let directive = crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: None,
            continuation_message: "continue".into(),
            ..Default::default()
        };
        let role = store::ReloadRecoveryRole::InterruptedPeer;
        store::persist_intent("reload-1", &id, role, directive, "reload").unwrap();
        daemon(&cli.restarted(), move |server| async move {
            let mut client = Client::connect(&server, &id, &[]).await;
            lines(&mut client, DAY / 2).await;
            let mut later = Client::connect(&server, &id, &[]).await;
            later
                .until(|event| {
                    let ServerEvent::History {
                        reload_recovery, ..
                    } = event
                    else {
                        return false;
                    };
                    // A turn that already ran is told as `accepted`, not offered.
                    let open = reload_recovery.as_ref().is_some_and(|d| !d.accepted);
                    assert_eq!(open, offered, "{script}");
                    true
                })
                .await;
        });
        assert_eq!(cli.sent().len(), if offered { 1 } else { 2 }, "{script}");
    }
}

/// One daemon on real threads and real time.
pub(super) fn real_daemon<
    P: Provider + 'static,
    T: Send + 'static,
    F: std::future::Future<Output = T>,
>(
    cli: &Arc<P>,
    body: impl FnOnce(Server) -> F + Send + 'static,
) -> T {
    let cli = cli.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(8)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move { body(Server::new(cli)).await })
    })
    .join()
    .unwrap()
}

/// A new attach. Some(true): the outcome was told, after the attach reply.
/// Some(false): before it. None: silence.
async fn told_after_reply(client: &mut Client) -> Option<bool> {
    let replied = std::sync::atomic::AtomicBool::new(false);
    let order = std::sync::atomic::Ordering::Relaxed;
    let told = client.until(|event| {
        replied.fetch_or(attached(event), order);
        matches!(event, ServerEvent::Error { .. })
    });
    // On a busy machine one attach took 16 s.
    let told = tokio::time::timeout(Duration::from_secs(60), told).await;
    told.is_ok().then(|| replied.load(order))
}

/// F2: every attach tells the client what became of the wait, after its reply.
fn every_attach_is_told(script: &'static str) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (mut silent, mut early) = (0, 0);
    for _ in 0..40 {
        let cli = Cli::new(script);
        let id = park(&cli, "deploy the release");
        let told = real_daemon(&cli.restarted(), move |server| async move {
            told_after_reply(&mut Client::connect(&server, &id, &[]).await).await
        });
        silent += usize::from(told.is_none());
        early += usize::from(told == Some(false));
    }
    eprintln!("{script}: {silent} of 40 attaches silent, {early} told before the reply");
    assert_eq!((silent, early), (0, 0), "{script}");
}

#[test]
fn b8d2_r_safe() {
    every_attach_is_told("L");
}

#[test]
fn b8d2_r_refused() {
    every_attach_is_told("N");
}

/// F2: the same for daemons that lived long enough to write their snapshots.
#[test]
fn b8d2_p_refused() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut silent = [0; 3];
    for _ in 0..3 {
        let (cli, id) = (Cli::new("N"), idle_session());
        let session = id.clone();
        real_daemon(&cli, move |server| async move {
            let mut client = Client::connect(&server, &session, &[]).await;
            client.until(attached).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
            let swarm = context(&server);
            assert!(run_live_turn_if_idle(&session, "deploy", None, &server.sessions, swarm).await);
            client.until(parked).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            std::mem::forget(client); // A client that leaves before the daemon dies ends the wait.
        });
        for silent in &mut silent {
            let session = id.clone();
            let told = real_daemon(&cli.restarted(), move |server| async move {
                // Attached until the daemon dies: leaving would end the wait.
                let mut client = Client::connect(&server, &session, &[]).await;
                let told = told_after_reply(&mut client).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                std::mem::forget(client);
                told
            });
            *silent += usize::from(told != Some(true));
        }
        assert_eq!(cli.sent().len(), 1);
    }
    eprintln!("silent attaches per restart: {silent:?} of 3");
    assert_eq!(silent, [0; 3]);
}
