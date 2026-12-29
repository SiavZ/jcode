// Purpose: Exercise forwarded wakes against busy, parked, mutating and replacement turns.
// Invariants: Recheck ownership at turn claim and drain queued work even when a replacement is rejected.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// The provider can change between the dispatcher's unlocked wake check and
/// the turn claim; the recheck under the agent lock still ends the wake.
async fn wake_test_agent(session_id: &str) -> Arc<Mutex<Agent>> {
    // Any model call fails, so a turn would end in an Error, not Done.
    let provider: Arc<dyn Provider> = Arc::new(UsageLimitedStreamProvider);
    let registry = Registry::new(Arc::clone(&provider)).await;
    let session = crate::session::Session::create_with_id(session_id.to_string(), None, None);
    Arc::new(Mutex::new(Agent::new_with_session(
        provider, registry, session, None,
    )))
}

/// Forward wake `token` as a client message; returns its terminal event and
/// whether a turn started.
async fn start_wake(agent: &Arc<Mutex<Agent>>, id: u64, token: &str) -> (ServerEvent, bool) {
    start_wake_as(agent, id, token, false).await
}

/// `member`: the session is a headless swarm member, so queued work drains.
async fn start_wake_as(
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    token: &str,
    member: bool,
) -> (ServerEvent, bool) {
    let wake = format!(
        "{} (wake {token})",
        jcode_message_types::PROVIDER_WAKE_MESSAGE
    );
    start_message_as(agent, id, wake, None, member, None, None).await
}

/// Send `content` as a client message, optionally on a lease the caller took
/// over from a cancelled retry.
async fn start_message_as(
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    content: String,
    active_skill: Option<String>,
    member: bool,
    claimed: Option<crate::agent::TurnLease>,
    replacement: Option<crate::server::usage_limit_resume::Replacement>,
) -> (ServerEvent, bool) {
    let session_id = agent.lock().await.session_id().to_string();
    start_message_in(
        &session_id,
        agent,
        id,
        content,
        active_skill,
        member,
        claimed,
        replacement,
    )
    .await
}

/// [`start_message_as`] for a known session, so the agent may already be held.
#[allow(clippy::too_many_arguments)]
async fn start_message_in(
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    id: u64,
    content: String,
    active_skill: Option<String>,
    member: bool,
    claimed: Option<crate::agent::TurnLease>,
    replacement: Option<crate::server::usage_limit_resume::Replacement>,
) -> (ServerEvent, bool) {
    let session_id = session_id.to_string();
    let (client_tx, mut client_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    if member {
        swarm_members.write().await.insert(
            session_id.clone(),
            SwarmMember {
                session_id: session_id.clone(),
                event_tx: mpsc::unbounded_channel().0,
                event_txs: HashMap::new(),
                working_dir: None,
                swarm_id: None,
                swarm_enabled: false,
                status: "ready".into(),
                detail: None,
                task_label: None,
                friendly_name: None,
                report_back_to_session_id: None,
                latest_completion_report: None,
                role: "agent".into(),
                joined_at: std::time::Instant::now(),
                last_status_change: std::time::Instant::now(),
                is_headless: true,
                output_tail: None,
                todo_progress: None,
                todo_items: Vec::new(),
                runtime: Default::default(),
            },
        );
    }
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (processing_done_tx, _processing_done_rx) = mpsc::unbounded_channel();
    let (mut processing, mut message_id, mut processing_session, mut task) =
        (false, None, None, None);
    start_processing_message_with_lease(
        &SessionAgents::default(),
        None,
        ProcessingMessage {
            inline_html: false,
            id,
            jarvis_voice: false,
            server_failover: false,
            content,
            images: Vec::new(),
            system_reminder: None,
            active_skill,
            typed: None,
        },
        &session_id,
        &mut ProcessingState {
            client_is_processing: &mut processing,
            message_id: &mut message_id,
            session_id: &mut processing_session,
            task: &mut task,
        },
        agent,
        &client_tx,
        &processing_done_tx,
        Vec::new(),
        &SwarmStatusRefs {
            members: &swarm_members,
            swarms_by_id: &swarms_by_id,
            event_history: &event_history,
            event_counter: &event_counter,
            event_tx: &swarm_event_tx,
        },
        claimed,
        None,
        replacement,
    )
    .await;
    let event = tokio::time::timeout(Duration::from_secs(5), client_rx.recv())
        .await
        .expect("terminal event")
        .expect("channel open");
    (event, task.is_some() || processing)
}

#[tokio::test]
async fn wake_rechecked_at_turn_claim_never_reaches_the_model() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_wake_recheck").await;
    let (event, started) = start_wake(&agent, 92, "gone").await;
    assert!(matches!(event, ServerEvent::Done { id: 92 }), "{event:?}");
    assert!(!started, "no turn was started");
}

/// A wake forwarded while another turn still holds the session joins its
/// queue instead of failing as "already processing".
#[tokio::test]
async fn wake_for_a_busy_session_joins_its_queue() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_wake_busy").await;
    let lease = agent.lock().await.claim_server_turn().expect("first turn");
    let (event, started) = start_wake(&agent, 93, "live").await;
    assert!(matches!(event, ServerEvent::Done { id: 93 }), "{event:?}");
    assert!(!started, "no turn was started");
    let queue = agent.lock().await.soft_interrupt_queue();
    let queued = queue.lock().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].source, SoftInterruptSource::BackgroundTask);
    drop(lease);
}

/// A wake that claims the turn while a prompt replacing a cancelled retry has
/// not yet taken it gives the turn back and joins the queue.
#[tokio::test]
async fn wake_yields_the_turn_to_a_replacing_prompt() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_wake_replacing").await;
    let ticket =
        crate::server::usage_limit_resume::register_pending_resume("session_wake_replacing");
    let replacement = crate::server::usage_limit_resume::cancel_pending_resume_for_replacement(
        "session_wake_replacing",
    );
    drop(ticket);
    let (event, started) = start_wake(&agent, 96, "live").await;
    let lease = agent.lock().await.claim_server_turn();
    drop(replacement);
    assert!(matches!(event, ServerEvent::Done { id: 96 }), "{event:?}");
    assert!(!started, "no turn was started");
    assert!(lease.is_ok(), "the replacing prompt can claim the turn");
    assert_eq!(
        agent
            .lock()
            .await
            .soft_interrupt_queue()
            .lock()
            .unwrap()
            .len(),
        1
    );
}

/// A wake forwarded while a mutation such as `/clear` holds the session is
/// drained by a runner of its own: no finishing turn would drain it.
#[tokio::test]
async fn wake_queued_behind_a_mutation_is_drained() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_wake_mutation").await;
    let mutation = agent
        .lock()
        .await
        .claim_runtime_mutation()
        .expect("mutation");
    let (event, started) = start_wake_as(&agent, 94, "gone", true).await;
    assert!(matches!(event, ServerEvent::Done { id: 94 }), "{event:?}");
    assert!(!started, "no turn was started");
    let queue = agent.lock().await.soft_interrupt_queue();
    // This provider knows no wake, so the drain drops it unrun.
    tokio::time::timeout(Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a runner drains the queued wake");
    drop(mutation);
}

#[tokio::test]
async fn rejected_replacement_drains_the_queue() {
    use jcode_agent_runtime::SoftInterruptSource;
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_rejected_replacement").await;
    let wake = format!(
        "{} (wake queued)",
        jcode_message_types::PROVIDER_WAKE_MESSAGE
    );
    let ticket =
        crate::server::usage_limit_resume::register_pending_resume("session_rejected_replacement");
    let replacement = crate::server::usage_limit_resume::cancel_pending_resume_for_replacement(
        "session_rejected_replacement",
    );
    drop(ticket);
    assert!(replacement.is_some(), "the retry is cancelled");
    let lease = {
        let guard = agent.lock().await;
        guard.queue_soft_interrupt(wake, Vec::new(), false, SoftInterruptSource::BackgroundTask);
        guard.claim_server_turn().expect("lease")
    };
    let (event, started) = start_message_as(
        &agent,
        95,
        "hello".into(),
        Some("no-such-skill".into()),
        true,
        Some(lease),
        replacement,
    )
    .await;
    assert!(matches!(event, ServerEvent::Error { .. }), "{event:?}");
    assert!(!started, "no turn was started");
    let queue = agent.lock().await.soft_interrupt_queue();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a runner drains the queued wake");
}

/// A live wake forwarded while a turn waits for a usage-limit reset joins that
/// turn's queue instead of cancelling its retry.
#[test]
fn wake_for_a_parked_turn_joins_its_queue() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control = SessionControlHandle::new(
        "session_parked_wake",
        Arc::clone(&queue),
        InterruptSignal::new(),
        InterruptSignal::new(),
    );
    let wake = format!("{} (wake live)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
    assert!(
        !queue_wake_for_parked_turn(&control, &wake),
        "no parked turn"
    );
    let ticket = crate::server::usage_limit_resume::register_pending_resume(&control.session_id);
    let queued = queue_wake_for_parked_turn(&control, &wake)
        && !queue_wake_for_parked_turn(&control, "hello");
    let pending = crate::server::usage_limit_resume::has_pending_resume(&control.session_id);
    crate::server::usage_limit_resume::cancel_pending_resume(&control.session_id);
    drop(ticket);
    assert!(queued && pending, "the retry stays and the wake is queued");
    assert_eq!(queue.lock().unwrap().len(), 1);
}

/// A wake forwarded while a user message replaces a cancelled retry joins the
/// queue, even after a second message found no retry to cancel.
#[test]
fn wake_during_a_replacement_joins_its_queue() {
    use crate::server::usage_limit_resume as resume;
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedReloadRecoveryEnv::new();
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control = SessionControlHandle::new(
        "session_replacing_wake",
        Arc::clone(&queue),
        InterruptSignal::new(),
        InterruptSignal::new(),
    );
    let wake = format!("{} (wake live)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
    let ticket = resume::register_pending_resume(&control.session_id);
    let first = resume::cancel_pending_resume_for_replacement(&control.session_id);
    drop(ticket);
    assert!(first.is_some(), "the first message cancels the retry");
    assert!(resume::cancel_pending_resume_for_replacement(&control.session_id).is_none());
    let queued = queue_wake_for_parked_turn(&control, &wake);
    drop(first);
    assert!(queued, "the wake waits for the replacing message");
    assert!(!resume::replacement_pending(&control.session_id));
    assert_eq!(queue.lock().unwrap().len(), 1);
}

/// A prompt must not wait on the request loop for a turn that holds the agent:
/// that turn may be waiting for this connection to read its approval answer.
#[tokio::test]
async fn prompt_while_another_turn_holds_the_agent_is_refused_promptly() {
    let _guard = crate::storage::lock_test_env();
    let _runtime = IsolatedRuntimeDir::new();
    let agent = wake_test_agent("session_prompt_busy_agent").await;
    let held = agent.lock().await;
    let (event, started) = tokio::time::timeout(
        Duration::from_secs(5),
        start_message_in(
            "session_prompt_busy_agent",
            &agent,
            96,
            "hello".into(),
            None,
            false,
            None,
            None,
        ),
    )
    .await
    .expect("the request loop is released");
    drop(held);
    assert!(
        matches!(event, ServerEvent::Error { id: 96, .. }),
        "{event:?}"
    );
    assert!(!started, "no turn was started");
}
