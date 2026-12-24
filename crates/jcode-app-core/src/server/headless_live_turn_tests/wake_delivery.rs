// Purpose: Exercise peer routing, provider filtering and completions arriving at turn end.
// Invariants: Reject stale or mismatched wakes under reservation and keep peer envelopes distinct.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_live_turn_tests/wake_delivery.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn/eligibility.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/live_turn/wake.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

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
        crate::server::background_tasks::dispatch_peer_message(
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
            crate::server::background_tasks::dispatch_peer_message(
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
    crate::server::background_tasks::dispatch_provider_turn_started(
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

/// A scheduled wake that had to wait looks like one that ran at once: no extra
/// card, and one message shown in the same way.
#[tokio::test]
async fn waited_scheduled_wake_looks_like_one_that_ran_at_once() {
    let mut shown = Vec::new();
    for busy in [false, true] {
        let (id, sessions, members, mut receiver, _home) = fixture(true, "ready", true).await;
        let agent = sessions.read().await.get(&id).unwrap().clone();
        let queue = agent.lock().await.soft_interrupt_queue();
        let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue)])));
        let (swarm_tx, _) = broadcast::channel(16);
        let (client_tx, _client_rx) = mpsc::unbounded_channel();
        let holder = if busy { Some(agent.lock().await) } else { None };
        crate::server::client_actions::handle_notify_session(
            1,
            id.clone(),
            "[Scheduled task] check the build".into(),
            crate::server::client_actions::NotifySessionContext {
                sessions: &sessions,
                soft_interrupt_queues: &queues,
                client_connections: &Arc::default(),
                swarm_members: &members,
                swarms_by_id: &Arc::default(),
                event_history: &Arc::default(),
                event_counter: &Arc::default(),
                swarm_event_tx: &swarm_tx,
                client_event_tx: &client_tx,
            },
        )
        .await;
        drop(holder);
        let receiver = receiver.as_mut().unwrap();
        let mut cards = 0;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let event = match receiver.recv().await.expect("turn event") {
                    ServerEvent::TurnEvent { event, .. } => *event,
                    event => event,
                };
                match event {
                    ServerEvent::Notification { .. } => cards += 1,
                    ServerEvent::Done { .. } => break,
                    _ => {}
                }
            }
        })
        .await
        .expect("the wake runs a turn");
        let agent = agent.lock().await;
        let messages: Vec<_> = agent
            .messages()
            .iter()
            .filter(|message| format!("{:?}", message.content).contains("check the build"))
            .map(|message| format!("{:?} {:?}", message.role, message.display_role))
            .collect();
        assert_eq!(messages.len(), 1);
        shown.push((cards, messages));
    }
    assert_eq!(shown[0], shown[1]);
}
