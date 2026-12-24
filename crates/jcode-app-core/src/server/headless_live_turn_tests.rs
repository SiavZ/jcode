// Purpose: Exercise headless reservation, resume sweeps and the terminal lane selected for a wake.
// Invariants: Skip empty, detached, suspended and quota-owned sessions and reserve an eligible worker only once.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_resume_all.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/release_races.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/swarm_wakes.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
//! Restored headless workers own an Agent, not a client attachment.
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
use crate::server::SessionAgents;
use crate::tool::Registry;
use async_trait::async_trait;
use std::time::Instant;
use tokio::sync::mpsc;

#[derive(Clone)]
struct UnusedProvider;
#[async_trait]
impl Provider for UnusedProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        Ok(Box::pin(tokio_stream::iter([
            Ok(StreamEvent::TextDelta("resumed worker".into())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// Records the lane (`AM_ME`) each provider call ran as.
#[derive(Clone, Default)]
struct LaneProbe(Arc<std::sync::Mutex<Vec<Option<String>>>>);
#[async_trait]
impl Provider for LaneProbe {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        self.0
            .lock()
            .unwrap()
            .push(crate::hooks::current_client_terminal_var("AM_ME"));
        UnusedProvider
            .complete(messages, tools, system, resume)
            .await
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

type Fixture = (
    String,
    SessionAgents,
    Arc<RwLock<HashMap<String, SwarmMember>>>,
    Option<mpsc::UnboundedReceiver<ServerEvent>>,
    TestHome,
);

/// A private `JCODE_HOME` held under the env lock for the whole test. The
/// turns these tests run persist session state; resolved from a shared
/// `JCODE_HOME` that another test points at its temp dir and then deletes,
/// a turn fails with "No such file or directory".
struct TestHome {
    previous: Option<std::ffi::OsString>,
    _dir: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl TestHome {
    fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let dir = tempfile::tempdir().expect("temp JCODE_HOME");
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", dir.path());
        Self {
            previous,
            _dir: dir,
            _lock: lock,
        }
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

async fn fixture(headless: bool, status: &str, attached: bool) -> Fixture {
    fixture_with(Arc::new(UnusedProvider), headless, status, attached).await
}

async fn fixture_with(
    provider: Arc<dyn Provider>,
    headless: bool,
    status: &str,
    attached: bool,
) -> Fixture {
    let home = TestHome::new();
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let id = agent.lock().await.session_id().to_string();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let receiver = if attached {
        Some(event_rx)
    } else {
        drop(event_rx);
        None
    };
    let member = SwarmMember {
        session_id: id.clone(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: false,
        status: status.into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: headless,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: Default::default(),
    };
    (
        id.clone(),
        Arc::new(crate::server::session_manager::SessionManager::from_agents(
            HashMap::from([(id.clone(), agent)]),
        )),
        Arc::new(RwLock::new(HashMap::from([(id, member)]))),
        receiver,
        home,
    )
}

#[tokio::test]
async fn restored_headless_worker_without_client_can_be_reserved_once() {
    let (id, sessions, members, _, _home) = fixture(true, "ready", false).await;
    let first = idle_live_agent(&id, &sessions, &members).await;
    assert!(first.is_some(), "restored Agent is a live headless runtime");
    assert!(idle_live_agent(&id, &sessions, &members).await.is_none());
    drop(first);
    assert!(idle_live_agent(&id, &sessions, &members).await.is_some());
}

#[tokio::test]
async fn detached_client_and_missing_headless_agent_are_not_live() {
    let (id, sessions, members, _, _home) = fixture(false, "ready", false).await;
    assert!(idle_live_agent(&id, &sessions, &members).await.is_none());
    let (stale_tx, stale_rx) = mpsc::unbounded_channel();
    drop(stale_rx);
    members
        .write()
        .await
        .get_mut(&id)
        .unwrap()
        .event_txs
        .insert("detached-client".into(), stale_tx);
    assert!(
        idle_live_agent(&id, &sessions, &members).await.is_none(),
        "closed cached attachments are not live"
    );
    members.write().await.get_mut(&id).unwrap().is_headless = true;
    sessions.clear_for_test().await;
    assert!(idle_live_agent(&id, &sessions, &members).await.is_none());
}

#[tokio::test]
async fn automatic_wakes_preserve_terminal_and_suspended_workers() {
    for status in ["stopped", "completed", "done", "suspended", "paused"] {
        let (id, sessions, members, _receiver, _home) = fixture(true, status, true).await;
        assert!(
            idle_live_agent(&id, &sessions, &members).await.is_none(),
            "must not wake {status}"
        );
    }
}

#[tokio::test]
async fn usage_limit_wait_owns_continuation_even_when_agent_is_unlocked() {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let ticket = crate::server::usage_limit_resume::register_pending_resume(&id);
    assert!(idle_live_agent(&id, &sessions, &members).await.is_none());
    assert!(crate::server::usage_limit_resume::has_pending_resume(&id));
    drop(ticket);
    assert!(idle_live_agent(&id, &sessions, &members).await.is_some());
}

async fn resume_all_count(
    sessions: &SessionAgents,
    members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> usize {
    let (swarm_tx, _) = broadcast::channel(16);
    let (client_tx, mut client_rx) = mpsc::unbounded_channel();
    crate::server::client_actions::handle_resume_all_sessions(
        7,
        sessions,
        members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
        &client_tx,
        None,
    )
    .await;
    match client_rx.recv().await.unwrap() {
        ServerEvent::ResumeAllResult { resumed, .. } => resumed,
        other => panic!("unexpected reply: {other:?}"),
    }
}

async fn add_unanswered_user(id: &str, sessions: &SessionAgents) {
    sessions
        .read()
        .await
        .get(id)
        .unwrap()
        .lock()
        .await
        .append_user_context_message("unfinished work", vec![])
        .unwrap();
}

#[tokio::test]
async fn resume_all_does_not_revive_stopped_completed_or_suspended_work() {
    for status in ["stopped", "completed", "done", "suspended", "paused"] {
        let (id, sessions, members, _receiver, _home) = fixture(true, status, true).await;
        add_unanswered_user(&id, &sessions).await;
        assert_eq!(
            resume_all_count(&sessions, &members).await,
            0,
            "must preserve {status}"
        );
    }
}

#[tokio::test]
async fn resume_all_does_not_bypass_pending_usage_limit_reset() {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    add_unanswered_user(&id, &sessions).await;
    let _ticket = crate::server::usage_limit_resume::register_pending_resume(&id);
    assert_eq!(resume_all_count(&sessions, &members).await, 0);
    assert!(crate::server::usage_limit_resume::has_pending_resume(&id));
}

#[tokio::test]
async fn resume_all_continues_restored_headless_worker_without_attachment() {
    let (id, sessions, members, _, _home) = fixture(true, "failed", false).await;
    add_unanswered_user(&id, &sessions).await;
    assert_eq!(resume_all_count(&sessions, &members).await, 1);
    assert_eq!(resume_all_count(&sessions, &members).await, 0);
    let agent = sessions.read().await.get(&id).unwrap().clone();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let agent = agent.lock().await;
        assert_eq!(
            agent.last_visible_conversation_role(),
            Some(crate::message::Role::Assistant)
        );
        assert_eq!(members.read().await[&id].status, "ready");
    })
    .await
    .expect("tracked resume must complete and release its reservation");
}

#[tokio::test]
async fn resume_all_does_not_continue_empty_restored_worker() {
    let (_id, sessions, members, _, _home) = fixture(true, "ready", false).await;
    assert_eq!(resume_all_count(&sessions, &members).await, 0);
}

#[tokio::test]
async fn server_started_turn_runs_as_the_lane_that_drove_the_session() {
    let probe = LaneProbe::default();
    let (id, sessions, members, _receiver, _home) =
        fixture_with(Arc::new(probe.clone()), false, "ready", true).await;
    let pane = |session_id: &str| crate::server::ClientConnectionInfo {
        client_id: "pane".into(),
        session_id: session_id.into(),
        client_instance_id: None,
        debug_client_id: None,
        connected_at: Instant::now(),
        last_seen: Instant::now(),
        is_processing: false,
        current_tool_name: None,
        terminal_env: vec![("AM_ME".into(), "hub-lane".into())],
        supports_user_response: false,
        ask_user_tx: None,
        disconnect_tx: mpsc::unbounded_channel().0,
    };
    let connections = Arc::new(RwLock::new(HashMap::from([("pane".into(), pane(&id))])));
    let refresh = crate::server::client_session::response_capability::refresh_session;
    refresh(&sessions, &connections, &id).await;
    // The pane leaving must not strip the lane from later wakes.
    connections.write().await.clear();
    refresh(&sessions, &connections, &id).await;

    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    assert!(run_live_turn_if_idle(&id, "peer message", None, &sessions, swarm).await);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while probe.0.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the peer message must start a turn");
    crate::session_env::remove_session_env(&id);
    assert_eq!(*probe.0.lock().unwrap(), vec![Some("hub-lane".to_string())]);
}

#[path = "headless_live_turn_tests/release_races.rs"]
mod release_races;
#[path = "headless_live_turn_tests/swarm_wakes.rs"]
mod swarm_wakes;
#[path = "headless_live_turn_tests/wake_delivery.rs"]
mod wake_delivery;
