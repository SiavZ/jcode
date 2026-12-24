// Purpose: Check who may continue a turn that a daemon SIGTERM cut: a second client, another prompt, a forwarded provider wake and a prompt that was never saved.
// Invariants: A cut turn is continued at most once, and finished work is never continued.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery_replays.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::server::reload_recovery as store;

fn continuation() -> String {
    crate::tool::selfdev::ReloadContext::interrupted_session_continuation_message()
}

/// The continuation as a terminal sends it again.
fn retry_text() -> String {
    format!(
        "{}{}",
        crate::tool::selfdev::EXECUTION_RETRY_PREFIX,
        continuation()
    )
}

/// What the previous daemon's SIGTERM handler leaves for a cut turn.
fn owe_continuation(session_id: &str) {
    owe(session_id, store::shutdown::SHUTDOWN_REASON);
}

fn owe(session_id: &str, reason: &str) {
    store::persist_intent(
        "shutdown-1",
        session_id,
        store::ReloadRecoveryRole::InterruptedPeer,
        crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: None,
            continuation_message: continuation(),
            ..Default::default()
        },
        reason,
    )
    .unwrap();
}

/// The end of request `id`: `None` for Done, or its error.
async fn ending(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    request: u64,
) -> Option<String> {
    loop {
        match receive(reader).await {
            ServerEvent::Done { id } if id == request => return None,
            ServerEvent::Error { id, message, .. } if id == request => return Some(message),
            _ => {}
        }
    }
}

async fn prompted_session(
    reader: &mut BufReader<crate::transport::ReadHalf>,
    writer: &mut crate::transport::WriteHalf,
    home: &std::path::Path,
) -> String {
    send(
        writer,
        json!({"type":"subscribe", "id":1, "working_dir":home}),
    )
    .await;
    let sid = receive_session_id(reader).await;
    send(
        writer,
        json!({"type":"message", "id":2, "content":"first prompt"}),
    )
    .await;
    assert_eq!(ending(reader, 2).await, None);
    sid
}

/// Two clients got the same directive. The second is told "busy" while the
/// first one's continuation runs. The ACP bridge waits on that answer and asks
/// again: then it must be a replay, not a second turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn second_client_continuation_starts_nothing_during_or_after_the_first() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    let connect = daemon_connections(provider.clone(), SessionAgents::default());
    let (_first, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    owe_continuation(&sid);
    let (_second, mut peer, mut peer_writer) = connect();
    send(
        &mut peer_writer,
        json!({"type":"subscribe", "id":1, "target_session_id":sid, "client_has_local_history":true}),
    )
    .await;
    assert_eq!(receive_session_id(&mut peer).await, sid);

    let resume = |id: u64| json!({"type":"message", "id":id, "content":"", "system_reminder":continuation()});
    send(&mut writer, resume(3)).await;
    provider.continuation_started.notified().await;
    send(&mut peer_writer, resume(4)).await;
    let busy = ending(&mut peer, 4)
        .await
        .expect("the first turn still runs");
    assert!(busy.contains("session is busy"), "{busy}");
    provider.release_continuation.notify_one();
    assert_eq!(ending(&mut reader, 3).await, None);
    send(&mut peer_writer, resume(5)).await;
    assert_eq!(ending(&mut peer, 5).await, None);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2, "one continuation");
}

/// Another client's prompt reaches the new daemon before the owner continues.
/// Returns how the owner's continuation ended and the provider calls it made.
async fn continuation_after_another_message(reason: &str) -> (Option<String>, usize) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    provider.release_continuation.notify_one();
    let connect = daemon_connections(provider.clone(), SessionAgents::default());
    let (_first, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    let (_second, mut peer, mut peer_writer) = connect();
    let attach = json!({"type":"subscribe", "id":1, "target_session_id":sid, "client_has_local_history":true});
    send(&mut peer_writer, attach).await;
    assert_eq!(receive_session_id(&mut peer).await, sid);
    owe(&sid, reason);
    let other = json!({"type":"message", "id":3, "content":"other prompt"});
    send(&mut peer_writer, other).await;
    assert_eq!(ending(&mut peer, 3).await, None);
    let before = provider.calls.load(Ordering::SeqCst);
    let resume = json!({"type":"message", "id":4, "content":"", "system_reminder":continuation()});
    send(&mut writer, resume).await;
    let end = ending(&mut reader, 4).await;
    (end, provider.calls.load(Ordering::SeqCst) - before)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn continuation_superseded_by_another_message_ends_with_an_error() {
    let reason = store::shutdown::SHUTDOWN_REASON;
    let (end, calls) = continuation_after_another_message(reason).await;
    let text = "Another message reached this session before the interrupted turn could continue. Your earlier message is in the conversation.";
    assert_eq!((end.as_deref(), calls), (Some(text), 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reload_continuation_still_runs_after_another_message() {
    assert_eq!(
        continuation_after_another_message("reload").await,
        (None, 1)
    );
}

/// The continuation ran and a later automatic turn is parked on a usage limit.
/// A client that asks for the same continuation again must not cancel that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replayed_continuation_keeps_a_parked_turn() {
    use crate::server::usage_limit_resume::{has_pending_resume, register_pending_resume};
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    provider.release_continuation.notify_one();
    let connect = daemon_connections(provider.clone(), SessionAgents::default());
    let (_client, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    owe_continuation(&sid);
    let resume = |id: u64| json!({"type":"message", "id":id, "content":"", "system_reminder":continuation()});
    send(&mut writer, resume(3)).await;
    assert_eq!(ending(&mut reader, 3).await, None);
    let _ticket = register_pending_resume(&sid);
    send(&mut writer, resume(4)).await;
    assert_eq!(ending(&mut reader, 4).await, None);
    assert!(has_pending_resume(&sid), "the replay cancelled the wait");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}

/// A terminal sends a failed continuation again with its execution-retry text
/// in front. Returns how the retry ended and the provider calls it made.
async fn prefixed_retry(superseded: bool) -> (Option<String>, usize) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    provider.release_continuation.notify_one();
    let connect = daemon_connections(provider.clone(), SessionAgents::default());
    let (_client, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    owe_continuation(&sid);
    let text = if superseded { "other prompt" } else { "" };
    let reminder = (!superseded).then(continuation);
    let first = json!({"type":"message", "id":3, "content":text, "system_reminder":reminder});
    send(&mut writer, first).await;
    assert_eq!(ending(&mut reader, 3).await, None);
    let before = provider.calls.load(Ordering::SeqCst);
    let retry = retry_text();
    let message = |id: u64, text: &str| json!({"type":"message", "id":id, "content":text, "system_reminder":retry});
    send(&mut writer, message(4, "")).await;
    let end = ending(&mut reader, 4).await;
    let calls = provider.calls.load(Ordering::SeqCst) - before;
    // A prompt that carries the same reminder is never swallowed.
    send(&mut writer, message(5, "next prompt")).await;
    assert_eq!(ending(&mut reader, 5).await, None);
    assert_eq!(provider.calls.load(Ordering::SeqCst) - before, calls + 1);
    (end, calls)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prefixed_retry_of_a_superseded_continuation_runs_nothing() {
    let error = crate::server::SUPERSEDED_CONTINUATION.to_owned();
    assert_eq!(prefixed_retry(true).await, (Some(error), 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prefixed_retry_of_a_continuation_that_ran_runs_nothing() {
    assert_eq!(prefixed_retry(false).await, (None, 0));
}

/// No other message exists. The first send was refused as busy, so the first
/// accepted one carries the retry text. Its turn fails: the next retry runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_continuation_first_accepted_with_the_retry_text_can_be_retried() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider {
        failures: &["Overloaded"],
        ..Default::default()
    };
    let agents = SessionAgents::default();
    let connect = daemon_connections(provider.clone(), agents.clone());
    let (_client, mut reader, mut writer) = connect();
    let subscribe = json!({"type":"subscribe", "id":1, "working_dir":home._home.path()});
    send(&mut writer, subscribe).await;
    let sid = receive_session_id(&mut reader).await;
    owe_continuation(&sid);
    let agent = agents.read().await.get(&sid).unwrap().clone();
    let lease = loop {
        if let Ok(lease) = agent.lock().await.claim_server_turn() {
            break lease;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let resume = |id: u64, reminder: String| json!({"type":"message", "id":id, "content":"", "system_reminder":reminder});
    send(&mut writer, resume(3, continuation())).await;
    assert!(ending(&mut reader, 3).await.is_some(), "a turn still runs");
    drop(lease);
    send(&mut writer, resume(4, retry_text())).await;
    let failed = ending(&mut reader, 4).await.expect("the provider failed");
    assert!(failed.contains("Overloaded"), "{failed}");
    let before = provider.calls.load(Ordering::SeqCst);
    send(&mut writer, resume(5, retry_text())).await;
    let end = ending(&mut reader, 5).await;
    let calls = provider.calls.load(Ordering::SeqCst) - before;
    assert_eq!((end, calls), (None, 1), "the cut turn is lost");
}

/// The first accepted continuation carries the retry text and runs to its end.
/// Returns the record it leaves, then how a second client's bare continuation
/// ended and the provider calls that made.
async fn bare_replay_after_a_prefixed_continuation(
    reason: &str,
) -> (store::ReloadRecoveryStatus, String, Option<String>, usize) {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    provider.release_continuation.notify_one();
    let connect = daemon_connections(provider.clone(), SessionAgents::default());
    let (_first, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    let (_second, mut peer, mut peer_writer) = connect();
    let attach = json!({"type":"subscribe", "id":1, "target_session_id":sid, "client_has_local_history":true});
    send(&mut peer_writer, attach).await;
    assert_eq!(receive_session_id(&mut peer).await, sid);
    owe(&sid, reason);
    let resume = |id: u64, reminder: String| json!({"type":"message", "id":id, "content":"", "system_reminder":reminder});
    send(&mut writer, resume(3, retry_text())).await;
    assert_eq!(ending(&mut reader, 3).await, None);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    let record = store::peek_for_session(&sid).unwrap().unwrap();
    send(&mut peer_writer, resume(4, continuation())).await;
    let end = ending(&mut peer, 4).await;
    let calls = provider.calls.load(Ordering::SeqCst) - 2;
    (record.status, record.reason, end, calls)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bare_replay_of_a_prefixed_continuation_that_ran_ends_normally() {
    let accepted = "client_message_accepted".to_owned();
    assert_eq!(
        bare_replay_after_a_prefixed_continuation(store::shutdown::SHUTDOWN_REASON).await,
        (store::ReloadRecoveryStatus::Delivered, accepted, None, 0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bare_replay_of_a_prefixed_reload_continuation_runs_nothing() {
    let accepted = "client_message_accepted".to_owned();
    assert_eq!(
        bare_replay_after_a_prefixed_continuation("reload").await,
        (store::ReloadRecoveryStatus::Delivered, accepted, None, 0)
    );
}

/// A parked turn holds the lease until its reset. A replay ends at once and
/// leaves it parked. A new prompt still ends the wait and runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replayed_continuation_ends_while_a_parked_turn_holds_the_lease() {
    use crate::server::usage_limit_resume::{has_pending_resume, register_pending_resume};
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = ContinuationProvider::default();
    provider.release_continuation.notify_one();
    let agents = SessionAgents::default();
    let connect = daemon_connections(provider.clone(), agents.clone());
    let (_client, mut reader, mut writer) = connect();
    let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
    owe_continuation(&sid);
    let resume = |id: u64| json!({"type":"message", "id":id, "content":"", "system_reminder":continuation()});
    send(&mut writer, resume(3)).await;
    assert_eq!(ending(&mut reader, 3).await, None);
    let agent = agents.read().await.get(&sid).unwrap().clone();
    let lease = loop {
        if let Ok(lease) = agent.lock().await.claim_server_turn() {
            break lease;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let ticket = register_pending_resume(&sid);
    send(&mut writer, resume(4)).await;
    assert_eq!(ending(&mut reader, 4).await, None);
    assert!(has_pending_resume(&sid), "the replay cancelled the wait");
    let parked = tokio::spawn(async move {
        while has_pending_resume(&sid) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop((ticket, lease));
    });
    let prompt = json!({"type":"message", "id":5, "content":"new prompt"});
    send(&mut writer, prompt).await;
    assert_eq!(ending(&mut reader, 5).await, None);
    parked.await.unwrap();
    assert_eq!(provider.calls.load(Ordering::SeqCst), 3);
}

#[path = "shutdown_recovery_replays.rs"]
mod replays;

/// A provider wake that a client forwards before it continues the cut turn is
/// not the client moving on. A stale one never becomes a turn at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forwarded_wake_leaves_the_owed_continuation_pending() {
    let _lock = crate::storage::lock_test_env();
    for live_wakes in [false, true] {
        let home = IsolatedReloadRecoveryEnv::new();
        let provider = ContinuationProvider {
            live_wakes,
            ..Default::default()
        };
        provider.release_continuation.notify_one();
        let connect = daemon_connections(provider.clone(), SessionAgents::default());
        let (_client, mut reader, mut writer) = connect();
        let sid = prompted_session(&mut reader, &mut writer, home._home.path()).await;
        owe_continuation(&sid);

        let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        send(
            &mut writer,
            json!({"type":"message", "id":3, "content":wake}),
        )
        .await;
        assert_eq!(ending(&mut reader, 3).await, None);
        let calls = 1 + usize::from(live_wakes);
        assert_eq!(provider.calls.load(Ordering::SeqCst), calls);
        assert!(
            store::has_pending_for_session(&sid),
            "wake retired the continuation, live_wakes={live_wakes}"
        );
        send(
            &mut writer,
            json!({"type":"message", "id":4, "content":"", "system_reminder":continuation()}),
        )
        .await;
        assert_eq!(ending(&mut reader, 4).await, None);
        assert_eq!(provider.calls.load(Ordering::SeqCst), calls + 1);
    }
}

/// SIGTERM closes the save gate, then a prompt is accepted. It never reaches
/// the disk, so the next daemon must not continue the finished work before it.
#[test]
fn prompt_accepted_after_the_save_gate_closed_leaves_no_intent() {
    const CHILD: &str = "JCODE_UNSAVED_PROMPT_CHILD";
    let runtime = || tokio::runtime::Runtime::new().unwrap();
    // The closed gate is process-global, as in a dying daemon: use a child.
    if let Some(home) = jcode_env::var_os(CHILD).map(std::path::PathBuf::from) {
        runtime().block_on(async {
            let members = Arc::new(RwLock::new(HashMap::new()));
            let provider = ContinuationProvider::default();
            let (_task, mut reader, mut writer) = daemon_connections_with_state(
                provider,
                SessionAgents::default(),
                Default::default(),
                members.clone(),
            )();
            let sid = prompted_session(&mut reader, &mut writer, &home).await;
            history_after_terminal(&mut reader, &mut writer).await;
            assert!(crate::session::drain_saves_for_shutdown(
                Duration::from_secs(5)
            ));
            send(
                &mut writer,
                json!({"type":"message", "id":4, "content":"second prompt"}),
            )
            .await;
            while !crate::turn_cancel_registry::has_active_turn(&sid) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            store::shutdown::persist_shutdown_intents(members.read().await.values());
            std::fs::write(home.join("sid"), sid).unwrap();
            // The parked save never returns.
            std::process::exit(0);
        });
    }
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let test = std::thread::current().name().unwrap().to_owned();
    let child = jcode_env::command(std::env::current_exe().unwrap())
        .args([&test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, home._home.path())
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    let sid = std::fs::read_to_string(home._home.path().join("sid")).unwrap();
    let saved = format!(
        "{:?}",
        crate::session::Session::load(&sid).unwrap().messages
    );
    assert!(saved.contains("first prompt") && !saved.contains("second prompt"));

    runtime().block_on(async {
        let provider = ContinuationProvider::default();
        let connect = daemon_connections(provider.clone(), SessionAgents::default());
        let (_client, mut reader, mut writer) = connect();
        send(
            &mut writer,
            json!({"type":"subscribe", "id":5, "target_session_id":sid}),
        )
        .await;
        assert_eq!(receive_session_id(&mut reader).await, sid);
        send(&mut writer, json!({"type":"get_history", "id":6})).await;
        loop {
            if let ServerEvent::History {
                id: 6,
                was_interrupted,
                reload_recovery,
                ..
            } = receive(&mut reader).await
            {
                assert_eq!(reload_recovery, None, "the finished work is offered again");
                assert_ne!(was_interrupted, Some(true));
                break;
            }
        }
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    });
}
