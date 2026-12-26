// Purpose: Race queued messages and background completions against locks, mutations and replacement prompts.
// Invariants: Wait for the current gate holder and preserve its terminal publication and queued work.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless_live_turn_tests/release_races.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-base/src/bus.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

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
    crate::server::background_tasks::dispatch_peer_message(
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

fn finished_task(session_id: &str, task_id: &str) -> crate::bus::BackgroundTaskCompleted {
    crate::bus::BackgroundTaskCompleted {
        task_id: task_id.into(),
        tool_name: "bash".into(),
        display_name: None,
        session_id: session_id.into(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "done\n".into(),
        output_file: std::env::temp_dir().join(format!("{task_id}.output")),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    }
}

/// What wakes a session.
enum Wake {
    FinishedTask,
    ScheduledTask,
    SwarmAwait,
    WorkerReport,
}

/// `wake` arrives while something that runs no turn, such as an attach, holds
/// the agent, and must start a turn once that lets go.
async fn runs_once_the_holder_lets_go(wake: Wake) {
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    let queues = Arc::new(RwLock::new(HashMap::from([(id.clone(), queue.clone())])));
    let (swarms, history, counter) = (Arc::default(), Arc::default(), Arc::default());
    let (swarm_tx, _) = broadcast::channel(16);
    let holder = agent.lock().await;
    match wake {
        Wake::FinishedTask => {
            let task = finished_task(&id, "bg-held");
            crate::server::background_tasks::dispatch_background_task_completion(
                &task, &sessions, &queues, &members, &swarms, &history, &counter, &swarm_tx,
            )
            .await;
        }
        Wake::ScheduledTask => {
            let ctx = crate::server::client_actions::NotifySessionContext {
                sessions: &sessions,
                soft_interrupt_queues: &queues,
                client_connections: &Arc::default(),
                swarm_members: &members,
                swarms_by_id: &swarms,
                event_history: &history,
                event_counter: &counter,
                swarm_event_tx: &swarm_tx,
                client_event_tx: &mpsc::unbounded_channel().0,
            };
            crate::server::client_actions::handle_notify_session(1, id, "wake".into(), ctx).await;
        }
        Wake::SwarmAwait => {
            let event = crate::bus::SwarmAwaitCompleted {
                session_id: id,
                completed: true,
                summary: "done".into(),
                notification: "all members are done".into(),
                notify: true,
                wake: true,
            };
            crate::server::background_tasks::dispatch_swarm_await_completion(
                &event, &sessions, &queues, &members, &swarms, &history, &counter, &swarm_tx,
            )
            .await;
        }
        Wake::WorkerReport => {
            let event = crate::bus::SwarmWorkerReported {
                session_id: id,
                worker_session_id: "worker".into(),
                notification: "parser tests pass".into(),
            };
            let swarm = LiveTurnSwarmContext::new(&members, &swarms, &history, &counter, &swarm_tx);
            crate::server::background_tasks::dispatch_swarm_worker_report(
                &event, &sessions, &queues, swarm,
            )
            .await;
        }
    }
    assert_eq!(queue.lock().unwrap().len(), 1);
    drop(holder);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the wake sits in the queue of an idle session");
}

#[tokio::test]
async fn finished_task_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::FinishedTask).await;
}

#[tokio::test]
async fn scheduled_task_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::ScheduledTask).await;
}

#[tokio::test]
async fn swarm_await_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::SwarmAwait).await;
}

#[tokio::test]
async fn worker_report_runs_once_a_brief_holder_lets_go() {
    runs_once_the_holder_lets_go(Wake::WorkerReport).await;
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

/// An attach starts what is queued. If the agent is held then by no turn, as
/// when the attach reads the model list, nothing else would start it.
#[tokio::test]
async fn an_attach_starts_a_queued_message_once_a_brief_holder_lets_go() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-8".into(),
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
    let held = agent.lock().await;
    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm).await;
    assert_eq!(
        queue.lock().unwrap().len(),
        1,
        "kept while the agent is held"
    );
    drop(held);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the message starts a turn");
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
    let ticket = crate::server::usage_limit_resume::register_pending_resume(&id);
    let replacement = crate::server::usage_limit_resume::cancel_pending_resume_for_replacement(&id)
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
    let task = finished_task(&id, "bg-mid-turn");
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

/// An attach starts what is queued while the model list or a settings request
/// may hold the agent. That holder runs no turn, so nobody else drains it.
#[tokio::test]
async fn a_queued_completion_runs_once_a_brief_holder_lets_go() {
    use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
    let (id, sessions, members, _receiver, _home) = fixture(true, "ready", true).await;
    let agent = sessions.read().await.get(&id).unwrap().clone();
    let queue = agent.lock().await.soft_interrupt_queue();
    queue.lock().unwrap().push(SoftInterruptMessage {
        content: "stranded completion bg-8".into(),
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
    let brief = Arc::clone(&agent).lock_owned().await;
    run_stranded_background_completions(id.clone(), Arc::clone(&agent), swarm).await;
    assert_eq!(
        queue.lock().unwrap().len(),
        1,
        "kept while the agent is held"
    );
    drop(brief);
    let started = async {
        while !queue.lock().unwrap().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(120), started)
        .await
        .expect("the message starts a turn");
}
