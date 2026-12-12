//! Restored headless workers own an Agent, not a client attachment.
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, Provider};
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
async fn peer_message_queued_as_a_turn_ends_resumes_with_reply_routing() {
    use jcode_agent_runtime::SoftInterruptSource;
    for (busy, body) in [
        (false, "Please check the build."),
        (true, "Please check the build."),
        (false, "Do nothing yet. No reply needed."),
        (true, "Do nothing yet. No reply needed."),
    ] {
        let (id, sessions, members, mut receiver, _home) = fixture(true, "ready", true).await;
        let agent = sessions.read().await.get(&id).unwrap().clone();
        let queue = agent.lock().await.soft_interrupt_queue();
        let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue.clone())])));
        let (swarm_tx, _) = broadcast::channel(16);
        let swarm = LiveTurnSwarmContext::new(
            &members,
            &Arc::new(RwLock::new(HashMap::new())),
            &Arc::new(RwLock::new(VecDeque::new())),
            &Arc::new(AtomicU64::new(0)),
            &swarm_tx,
        );
        let busy_guard = if busy { Some(agent.lock().await) } else { None };
        let notification =
            format!("<channel source=\"claude-peers\" from_id=\"peer-123\">\n{body}\n</channel>");
        super::super::background_tasks::dispatch_peer_message(
            &crate::bus::PeerMessageReceived {
                session_id: id.clone(),
                notification: notification.clone(),
            },
            &sessions,
            &queues,
            swarm.clone(),
        )
        .await;
        if busy {
            super::super::background_tasks::dispatch_peer_message(
                &crate::bus::PeerMessageReceived {
                    session_id: id.clone(),
                    notification: notification.replace("peer-123", "peer-456"),
                },
                &sessions,
                &queues,
                swarm.clone(),
            )
            .await;
            let pending = queue.lock().unwrap();
            assert_eq!(pending.len(), 2);
            assert_eq!(pending[0].source, SoftInterruptSource::PeerMessage);
            assert!(pending[0].content.contains("using the sender's from_id"));
        }
        drop(busy_guard);
        // Simulate the turn's completion after its last interrupt drain.
        run_stranded_background_completions(id.clone(), agent.clone(), swarm).await;
        let receiver = receiver.as_mut().unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let event = receiver.recv().await.expect("turn event");
                let event = match event {
                    ServerEvent::TurnEvent { event, .. } => *event,
                    event => event,
                };
                match event {
                    ServerEvent::Done { .. } => break,
                    ServerEvent::Error { message, .. } => panic!("peer wake failed: {message}"),
                    _ => {}
                }
            }
        })
        .await
        .expect("peer message wakes the session without user input");
        let agent = agent.lock().await;
        let deliveries: Vec<_> = agent
            .messages()
            .iter()
            .flat_map(|message| message.content.iter())
            .filter_map(|block| match block {
                crate::message::ContentBlock::Text { text, .. } if text.contains(&notification) => {
                    Some(text)
                }
                _ => None,
            })
            .collect();
        assert_eq!(deliveries.len(), 1, "peer message delivered once");
        assert!(deliveries[0].contains("using the sender's from_id"));
        assert!(deliveries[0].contains("Do not reply solely to acknowledge receipt unless asked"));
        assert!(deliveries[0].contains("If replying"));
        assert!(
            !deliveries[0].contains("peer-456"),
            "separate peers keep separate context entries"
        );
        if busy {
            assert_eq!(agent.messages().iter().flat_map(|message| message.content.iter())
                .filter(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.contains("peer-456"))).count(), 1);
        }
        assert!(queue.lock().unwrap().is_empty());
    }
}

/// A Claude Code wake for a session now on another provider starts no turn.
#[tokio::test]
async fn provider_wake_skips_a_session_on_another_provider() {
    let (id, sessions, members, mut receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let before = agent.lock().await.messages().len();
    let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue.clone())])));
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    super::super::background_tasks::dispatch_provider_turn_started(
        &crate::bus::ProviderTurnStarted {
            session_id: id.clone(),
            message: "Claude Code continued on its own.".into(),
        },
        &sessions,
        &queues,
        swarm,
    )
    .await;
    let receiver = receiver.as_mut().unwrap();
    let event = tokio::time::timeout(std::time::Duration::from_millis(300), receiver.recv()).await;
    assert!(event.is_err(), "no turn: {event:?}");
    assert!(queue.lock().unwrap().is_empty());
    assert_eq!(agent.lock().await.messages().len(), before);
}

/// The provider is checked again under the lock that reserves the turn, so a
/// switch between the first check and the reservation still starts no turn.
#[tokio::test]
async fn refused_agent_under_the_reserving_lock_starts_no_turn() {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let started = run_live_turn_if_idle_and(&id, "wake", &sessions, swarm, |_| false).await;
    assert_eq!(started, None);
    assert!(
        idle_live_agent(&id, &sessions, &members).await.is_some(),
        "not reserved"
    );
}

#[tokio::test]
async fn completion_queued_as_a_turn_ends_starts_the_follow_up_turn() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    for (content, source) in [
        ("user note stays queued", SoftInterruptSource::User),
        (
            "stranded completion bg-1",
            SoftInterruptSource::BackgroundTask,
        ),
    ] {
        queue.lock().unwrap().push(SoftInterruptMessage {
            content: content.into(),
            images: Vec::new(),
            urgent: false,
            source,
            client_id: None,
        });
    }
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );

    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm).await;

    let pending: Vec<_> = queue
        .lock()
        .unwrap()
        .iter()
        .map(|message| message.content.clone())
        .collect();
    assert_eq!(pending, vec!["user note stays queued".to_string()]);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            {
                let agent = agent.lock().await;
                if agent.last_visible_conversation_role() == Some(crate::message::Role::Assistant) {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stranded completion must start a follow-up turn");
}

/// A queued wake with nothing to show (this provider cannot adopt it) is
/// dropped, not run as a turn.
#[tokio::test]
async fn stranded_stale_wake_starts_no_turn() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let before = agent.lock().await.messages().len();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: format!(
            "{} (wake abc123)",
            jcode_message_types::PROVIDER_WAKE_MESSAGE
        ),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm).await;
    assert!(queue.lock().unwrap().is_empty());
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(agent.lock().await.messages().len(), before, "no turn");
    assert!(
        idle_live_agent(&id, &sessions, &members).await.is_some(),
        "not reserved"
    );
}

#[tokio::test]
async fn stranded_completion_starts_after_the_client_releases_the_finished_turn() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-2".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    // A finished client turn: its lease is gone, but the client's completion
    // reconciler still holds the turn's publication pin.
    let (pin, released) = {
        let lease = agent.lock().await.claim_server_turn().unwrap();
        (lease.publication_pin(), lease.released())
    };
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );

    let follow_up = spawn_stranded_background_completions_after_release(
        released,
        id.clone(),
        Arc::clone(&agent),
        swarm,
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!follow_up.is_finished(), "must wait for the pin");
    assert_eq!(queue.lock().unwrap().len(), 1);

    drop(pin);
    follow_up.await.unwrap();
    assert!(queue.lock().unwrap().is_empty());
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            {
                let agent = agent.lock().await;
                if agent.last_visible_conversation_role() == Some(crate::message::Role::Assistant) {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the stranded completion must start a follow-up turn");
}

/// A client queuing a wake holds the agent mutex, but runs no turn that
/// would drain it; the runner waits for the mutex instead of giving up.
#[tokio::test]
async fn stranded_wake_starts_after_a_client_queued_it_under_the_mutex() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let released = {
        let lease = agent.lock().await.claim_server_turn().unwrap();
        lease.released()
    };
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let forwarding_client = agent.lock().await;
    let follow_up = spawn_stranded_background_completions_after_release(
        released,
        id.clone(),
        Arc::clone(&agent),
        swarm,
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-3".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    drop(forwarding_client);
    follow_up.await.unwrap();
    assert!(queue.lock().unwrap().is_empty(), "the runner took the wake");
}

/// A message queued while a request that runs no turn (e.g. saving a
/// setting) holds the agent mutex is delivered once that request ends.
#[tokio::test]
async fn message_queued_behind_a_settings_lock_is_delivered() {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue.clone())])));
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let settings_request = agent.lock().await;
    super::super::background_tasks::dispatch_peer_message(
        &crate::bus::PeerMessageReceived {
            session_id: id.clone(),
            notification: "<channel source=\"claude-peers\" from_id=\"p\">hi</channel>".into(),
        },
        &sessions,
        &queues,
        swarm,
    )
    .await;
    assert_eq!(queue.lock().unwrap().len(), 1);
    drop(settings_request);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the queued message must be delivered");
}

/// A runner that finds a finishing turn still holding its lease keeps the
/// message and looks again once the lease is released.
#[tokio::test]
async fn stranded_message_retries_after_a_finishing_turn_lets_go() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    // The finishing turn: past its final drain, still holding its lease.
    let lease = agent.lock().await.claim_server_turn().unwrap();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-4".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let runner = spawn_stranded_background_completions_after_release(
        std::future::ready(()),
        id.clone(),
        Arc::clone(&agent),
        swarm,
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        queue.lock().unwrap().len(),
        1,
        "kept while the lease is held"
    );
    drop(lease);
    tokio::time::timeout(std::time::Duration::from_secs(5), runner)
        .await
        .expect("the runner retries after the release")
        .unwrap();
    assert!(
        queue.lock().unwrap().is_empty(),
        "the message started a turn"
    );
}

/// A runner waiting for a finishing turn never takes the turn gate, so a
/// client that waited first claims the agent once the turn ends.
#[tokio::test]
async fn waiting_runner_does_not_take_the_gate_from_a_client() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let lease = agent.lock().await.claim_server_turn().unwrap();
    let signal = agent.lock().await.turn_release_signal();
    let client_agent = Arc::clone(&agent);
    let client = tokio::spawn(async move {
        signal.wait().await;
        client_agent.lock().await.claim_server_turn().is_ok()
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-5".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let _runner = spawn_stranded_background_completions_after_release(
        std::future::ready(()),
        id.clone(),
        Arc::clone(&agent),
        swarm,
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    drop(lease);
    assert!(
        client.await.unwrap(),
        "the client claims the ended turn's agent"
    );
}

/// A message queued while a runtime mutation (e.g. `/clear` in another
/// window) holds the agent is delivered once the mutation ends.
#[tokio::test]
async fn message_queued_during_a_mutation_is_delivered_after_it() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let mutation = agent.lock().await.claim_runtime_mutation().unwrap();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-6".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    let runner = spawn_stranded_background_completions_after_release(
        std::future::ready(()),
        id.clone(),
        Arc::clone(&agent),
        swarm,
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(queue.lock().unwrap().len(), 1, "kept during the mutation");
    drop(mutation);
    tokio::time::timeout(std::time::Duration::from_secs(5), runner)
        .await
        .expect("the runner retries after the mutation")
        .unwrap();
    assert!(
        queue.lock().unwrap().is_empty(),
        "the message started a turn"
    );
}

/// While a user message replaces a cancelled usage-limit retry, automatic
/// turns stay refused, so a queued message cannot take the agent first.
#[tokio::test]
async fn queued_message_waits_while_a_prompt_replaces_a_retry() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let ticket = super::super::usage_limit_resume::register_pending_resume(&id);
    let replacement = super::super::usage_limit_resume::cancel_pending_resume_for_replacement(&id)
        .expect("the parked retry is cancelled");
    drop(ticket);
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-7".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    });
    let (swarm_tx, _) = broadcast::channel(16);
    let swarm = LiveTurnSwarmContext::new(
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    );
    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm.clone()).await;
    assert_eq!(queue.lock().unwrap().len(), 1, "refused while replacing");
    drop(replacement);
    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm).await;
    assert!(
        queue.lock().unwrap().is_empty(),
        "admitted once the prompt claimed"
    );
}

/// A completion retried while a client turn released the agent mutex but
/// still owns its turn lease must neither run nor supersede that turn: the
/// turn keeps its terminal publication and its own drain delivers the
/// completion, which stays queued.
#[tokio::test]
async fn completion_retry_leaves_the_active_turn_its_terminal_event() {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let lease = agent.lock().await.claim_server_turn().unwrap();
    let publication = crate::server::swarm::begin_turn_publication(&id).await;
    let task = crate::bus::BackgroundTaskCompleted {
        task_id: "bg-mid-turn".into(),
        tool_name: "bash".into(),
        display_name: None,
        session_id: id.clone(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".into(),
        output_file: std::env::temp_dir().join("bg-mid-turn.output"),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    };
    let (swarm_tx, _) = broadcast::channel(16);

    crate::server::background_tasks::dispatch_background_task_completion(
        &task,
        &sessions,
        &Arc::new(RwLock::new(HashMap::new())),
        &members,
        &Arc::new(RwLock::new(HashMap::new())),
        &Arc::new(RwLock::new(VecDeque::new())),
        &Arc::new(AtomicU64::new(0)),
        &swarm_tx,
    )
    .await;

    let pending: Vec<_> = queue
        .lock()
        .unwrap()
        .iter()
        .map(|message| message.content.clone())
        .collect();
    assert_eq!(pending.len(), 1, "left queued for the turn's own drain");
    assert!(pending[0].contains("bg-mid-turn"));
    let mut completed = false;
    publication.complete(async { completed = true }).await;
    assert!(completed, "the active turn must still publish Done/Error");
    drop(lease);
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
