// Purpose: Check over the daemon socket which copy of a continuation runs when two clients or a stopped turn send it again.
// Invariants: A continuation that ran to its end or was stopped by the user asks no model again.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery_replays.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/shutdown_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

type Reader = BufReader<crate::transport::ReadHalf>;

/// Two attached clients of one session whose turn a SIGTERM cut.
struct TwoClients {
    provider: ContinuationProvider,
    sid: String,
    first: (Reader, crate::transport::WriteHalf),
    second: (Reader, crate::transport::WriteHalf),
    _tasks: Vec<Box<dyn std::any::Any>>,
    _home: IsolatedReloadRecoveryEnv,
}

impl TwoClients {
    async fn new(provider: ContinuationProvider) -> Self {
        let home = IsolatedReloadRecoveryEnv::new();
        let connect = daemon_connections(provider.clone(), SessionAgents::default());
        let (one, mut reader, mut writer) = connect();
        let subscribe = json!({"type":"subscribe", "id":1, "working_dir":home._home.path()});
        send(&mut writer, subscribe).await;
        let sid = receive_session_id(&mut reader).await;
        let (two, mut peer, mut peer_writer) = connect();
        let attach = json!({"type":"subscribe", "id":1, "target_session_id":sid, "client_has_local_history":true});
        send(&mut peer_writer, attach).await;
        assert_eq!(receive_session_id(&mut peer).await, sid);
        Self {
            provider,
            sid,
            first: (reader, writer),
            second: (peer, peer_writer),
            _tasks: vec![Box::new(one), Box::new(two)],
            _home: home,
        }
    }

    fn calls(&self) -> usize {
        self.provider.calls.load(Ordering::SeqCst)
    }
}

/// Sends hidden text without a prompt and returns how it ended. The clients use
/// different request ids: each sees the end of the other one's turn.
async fn remind(
    (reader, writer): &mut (Reader, crate::transport::WriteHalf),
    id: u64,
    reminder: &str,
) -> Option<String> {
    let resume = json!({"type":"message", "id":id, "content":"", "system_reminder":reminder});
    send(writer, resume).await;
    ending(reader, id).await
}

/// What a client that asks for the history now is told to continue.
async fn offer(
    (reader, writer): &mut (Reader, crate::transport::WriteHalf),
) -> Option<crate::protocol::ReloadRecoverySnapshot> {
    send(writer, json!({"type":"get_history", "id":90})).await;
    loop {
        if let ServerEvent::History {
            id: 90,
            reload_recovery,
            ..
        } = receive(reader).await
        {
            return reload_recovery;
        }
    }
}

/// F-B6-11, F-B6-12: the first delivery failed, so both terminals hold a retry.
/// The first retry runs the cut work to its end. The second one is its replay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_clients_that_retry_a_failed_continuation_run_it_once() {
    let _lock = crate::storage::lock_test_env();
    let mut clients = TwoClients::new(ContinuationProvider {
        failures: &["Overloaded"],
        ..Default::default()
    })
    .await;
    owe_continuation(&clients.sid);
    let failed = remind(&mut clients.first, 3, &continuation()).await;
    assert!(failed.is_some_and(|error| error.contains("Overloaded")));
    let failed = clients.calls();
    assert_eq!(remind(&mut clients.first, 4, &retry_text()).await, None);
    assert_eq!(clients.calls(), failed + 1, "the failed turn is retried");
    for id in [14, 15] {
        assert_eq!(remind(&mut clients.second, id, &retry_text()).await, None);
    }
    assert_eq!(clients.calls(), failed + 1, "the work ran a second time");
}

/// F-B6-13: a terminal joins its cloud reminder behind the continuation.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn continuation_with_text_behind_it_is_delivered_once() {
    let _lock = crate::storage::lock_test_env();
    let mut clients = TwoClients::new(ContinuationProvider::default()).await;
    owe(&clients.sid, "reload");
    let joined = format!("{}\n\ncloud reminder", continuation());
    clients.provider.release_continuation.notify_one();
    assert_eq!(remind(&mut clients.first, 3, &joined).await, None);
    assert_eq!(clients.calls(), 1);
    assert!(!store::has_pending_for_session(&clients.sid));
    assert_eq!(remind(&mut clients.second, 13, &continuation()).await, None);
    assert_eq!(clients.calls(), 1, "the work ran a second time");
}

/// F-B6-7: another message took the cut turn's place. The text behind the
/// continuation still reaches the model, the continuation itself does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn text_behind_a_superseded_continuation_runs_without_it() {
    let _lock = crate::storage::lock_test_env();
    let mut clients = TwoClients::new(ContinuationProvider::default()).await;
    owe_continuation(&clients.sid);
    let other = json!({"type":"message", "id":13, "content":"other prompt"});
    send(&mut clients.second.1, other).await;
    assert_eq!(ending(&mut clients.second.0, 13).await, None);
    clients.provider.release_continuation.notify_one();
    let joined = format!("{}\n\ncloud reminder", continuation());
    assert_eq!(remind(&mut clients.first, 3, &joined).await, None);
    assert_eq!(clients.calls(), 2);
    let saved = crate::session::Session::load(&clients.sid).unwrap();
    let saved = format!("{:?}", saved.messages);
    assert!(saved.contains("cloud reminder"), "{saved}");
    assert!(
        !saved.contains(continuation().trim()),
        "the superseded continuation ran: {saved}"
    );
}

/// F-B6-3: while another client's continuation runs, a client that attaches
/// late learns from its History that the cut turn is taken care of.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_client_learns_that_the_continuation_already_runs() {
    let _lock = crate::storage::lock_test_env();
    let mut clients = TwoClients::new(ContinuationProvider::default()).await;
    let sid = clients.sid.clone();
    let prompt = json!({"type":"message", "id":2, "content":"first prompt"});
    send(&mut clients.first.1, prompt).await;
    assert_eq!(ending(&mut clients.first.0, 2).await, None);
    owe_continuation(&sid);
    let resume = json!({"type":"message", "id":3, "content":"", "system_reminder":continuation()});
    send(&mut clients.first.1, resume).await;
    clients.provider.continuation_started.notified().await;
    let running = offer(&mut clients.second).await;
    clients.provider.release_continuation.notify_one();
    assert_eq!(ending(&mut clients.first.0, 3).await, None);
    let ran = offer(&mut clients.second).await;
    for (id, offer, when) in [(14, running, "running"), (15, ran, "ran")] {
        let offer = offer.unwrap_or_else(|| panic!("no answer while it {when}"));
        assert!(offer.accepted, "{when}: offered as new work");
        let end = remind(&mut clients.second, id, &offer.continuation_message).await;
        assert_eq!(end, None, "{when}");
    }
    assert_eq!(clients.calls(), 2);
}

/// Stop ends the work for everyone. The stall guard stops only to send again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_retrying_client_may_continue_a_stopped_continuation() {
    let _lock = crate::storage::lock_test_env();
    for (retry, more) in [(false, 0), (true, 1)] {
        let mut clients = TwoClients::new(ContinuationProvider::default()).await;
        let prompt = json!({"type":"message", "id":2, "content":"first prompt"});
        send(&mut clients.first.1, prompt).await;
        assert_eq!(ending(&mut clients.first.0, 2).await, None);
        owe_continuation(&clients.sid);
        let resume =
            json!({"type":"message", "id":3, "content":"", "system_reminder":continuation()});
        send(&mut clients.first.1, resume).await;
        clients.provider.continuation_started.notified().await;
        let stop = json!({"type":"cancel", "id":4, "retry":retry});
        send(&mut clients.first.1, stop).await;
        ending(&mut clients.first.0, 3).await;
        let before = clients.calls();
        assert_eq!(remind(&mut clients.first, 5, &retry_text()).await, None);
        assert_eq!(clients.calls() - before, more, "retry={retry}");
    }
}
