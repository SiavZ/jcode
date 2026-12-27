// Purpose: Race cascade stop and reassignment against turn admission, publication and quota waits.
// Invariants: Never resurrect a stopped worker or remove the successor’s durable resume record.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control_tests/cancellation.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── external: anyhow [test]
// ├── external: async-trait [test]
// ├── external: chrono [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct CascadeBlockedTaskProvider {
    calls: Arc<std::sync::atomic::AtomicUsize>,
    limited: bool,
}

#[async_trait]
impl Provider for CascadeBlockedTaskProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.limited {
            return Ok(Box::pin(stream::iter(vec![Err(
                jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                    anyhow::anyhow!("Usage limit reached for the assigned worker"),
                    Some(Duration::from_secs(20)),
                ),
            )])));
        }
        futures::future::pending().await
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

async fn assigned_task_cascade_stays_stopped(limited: bool) {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let home = tempfile::TempDir::new().expect("isolated home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let swarm_id = "assigned-cascade-swarm";
    let coord = "assigned-cascade-owner";
    let worker = "assigned-cascade-worker";
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider: Arc<dyn Provider> = Arc::new(CascadeBlockedTaskProvider {
        calls: calls.clone(),
        limited,
    });
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let mut worker_member = owned_member(worker, swarm_id, "queued", coord);
    worker_member.is_headless = true;
    let (tx, mut rx) = mpsc::unbounded_channel();
    worker_member.event_tx = tx;
    let members = Arc::new(RwLock::new(HashMap::from([
        (coord.to_string(), member(coord, swarm_id, "ready")),
        (worker.to_string(), worker_member),
    ])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        HashSet::from([coord.to_string(), worker.to_string()]),
    )])));
    let mut plan = VersionedPlan::new();
    let mut item = plan_item("assigned-cascade-task", "queued", "high", &[]);
    item.assigned_to = Some(worker.to_string());
    plan.items.push(item);
    let plans = Arc::new(RwLock::new(HashMap::from([(swarm_id.to_string(), plan)])));
    let runner = super::super::spawn_assigned_task_run(
        agent.clone(),
        worker.to_string(),
        swarm_id.to_string(),
        "assigned-cascade-task".to_string(),
        "original assigned request".to_string(),
        members.clone(),
        swarms.clone(),
        plans.clone(),
        Arc::new(RwLock::new(HashMap::from([(
            swarm_id.to_string(),
            coord.to_string(),
        )]))),
        Arc::new(RwLock::new(VecDeque::new())),
        Arc::new(AtomicU64::new(1)),
        broadcast::channel(256).0,
    );
    let mut reached_barrier = false;
    for _ in crate::server::usage_limit_resume_tests::yields() {
        let requested = calls.load(std::sync::atomic::Ordering::SeqCst) == 1;
        let waiting = !limited
            || (members.read().await[worker].status == "rate_limited"
                && crate::server::usage_limit_resume::has_pending_resume(worker));
        if requested && waiting {
            reached_barrier = true;
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        reached_barrier,
        "assigned task must reach its provider/wait barrier"
    );
    let stopped = crate::server::swarm::cancel_spawned_descendant_turns(
        coord, &members, &swarms, None, None, None,
    )
    .await;
    assert_eq!(stopped, vec![worker.to_string()]);
    tokio::time::timeout(Duration::from_secs(3), runner)
        .await
        .expect("cascade must terminate the assigned runner")
        .unwrap();
    tokio::time::sleep(Duration::from_secs(100)).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "cancelled initial requests and quota timers must not call the provider again"
    );
    let state = members.read().await;
    assert_eq!(state[worker].status, "stopped");
    assert!(state[worker].latest_completion_report.is_none());
    drop(state);
    assert_ne!(plans.read().await[swarm_id].items[0].status, "done");
    assert!(!crate::server::usage_limit_resume::has_pending_resume(
        worker
    ));
    assert!(
        agent.try_lock().is_ok(),
        "cancelled runner must release its reservation"
    );
    let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, ServerEvent::Done { .. })),
        "cancelled assignment must not publish terminal success: {events:?}"
    );
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[tokio::test(start_paused = true)]
async fn assigned_task_initial_request_cascade_does_not_publish_completion() {
    assigned_task_cascade_stays_stopped(false).await;
}

#[tokio::test(start_paused = true)]
async fn assigned_task_quota_wait_cascade_never_retries_or_resurrects_worker() {
    assigned_task_cascade_stays_stopped(true).await;
}

#[tokio::test(start_paused = true)]
async fn stale_assigned_runner_preserves_successor_durable_wait() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let home = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let (swarm_id, coord, worker) = ("stale-assignment-swarm", "stale-owner", "stale-worker");
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let provider: Arc<dyn Provider> = Arc::new(LimitedOnceProvider {
        calls: calls.clone(),
    });
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let mut worker_member = owned_member(worker, swarm_id, "ready", coord);
    worker_member.is_headless = true;
    let (tx, _rx) = mpsc::unbounded_channel();
    worker_member.event_tx = tx;
    let members = Arc::new(RwLock::new(HashMap::from([
        (coord.to_string(), member(coord, swarm_id, "ready")),
        (worker.to_string(), worker_member),
    ])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        HashSet::from([coord.to_string(), worker.to_string()]),
    )])));
    let mut plan = VersionedPlan::new();
    for (id, status, assignee) in [
        ("successor", "queued", worker),
        ("old-completed", "done", worker),
        ("old-reassigned", "running", "different-worker"),
    ] {
        let mut item = plan_item(id, status, "high", &[]);
        item.assigned_to = Some(assignee.to_string());
        plan.items.push(item);
    }
    let plans = Arc::new(RwLock::new(HashMap::from([(swarm_id.to_string(), plan)])));
    let coordinators = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        coord.to_string(),
    )])));
    let history = Arc::new(RwLock::new(VecDeque::new()));
    let counter = Arc::new(AtomicU64::new(1));
    let events = broadcast::channel(256).0;
    let run = |task: &str| {
        super::super::spawn_assigned_task_run(
            agent.clone(),
            worker.to_string(),
            swarm_id.to_string(),
            task.to_string(),
            format!("assignment for {task}"),
            members.clone(),
            swarms.clone(),
            plans.clone(),
            coordinators.clone(),
            history.clone(),
            counter.clone(),
            events.clone(),
        )
    };
    let successor = run("successor");
    let mut state = None;
    for _ in crate::server::usage_limit_resume_tests::yields() {
        state = crate::server::usage_limit_resume::pending_state(worker).unwrap();
        if state.is_some() && members.read().await[worker].status == "rate_limited" {
            break;
        }
        tokio::task::yield_now().await;
    }
    let before = state.expect("successor must register a durable provider wait");
    for stale_task in ["old-completed", "old-reassigned"] {
        run(stale_task).await.unwrap();
        assert!(crate::server::usage_limit_resume::has_pending_resume(
            worker
        ));
        let after = crate::server::usage_limit_resume::pending_state(worker)
            .unwrap()
            .expect("stale assignment must preserve successor's disk record");
        assert_eq!(before.generation, after.generation);
        assert_eq!(before.resume_at, after.resume_at);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(members.read().await[worker].status, "rate_limited");
    }
    tokio::time::timeout(Duration::from_secs(100), successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(plans.read().await[swarm_id].items[0].status, "done");
    assert!(!crate::server::usage_limit_resume::has_pending_resume(
        worker
    ));
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[tokio::test(start_paused = true)]
async fn reassignment_during_publication_contention_preserves_successor_wait() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let home = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let (swarm_id, worker, task) = ("claim-race-swarm", "claim-race-worker", "claim-race-task");
    let mut item = plan_item(task, "running", "high", &[]);
    item.assigned_to = Some(worker.to_string());
    let mut plan = VersionedPlan::new();
    plan.items.push(item);
    let plans = Arc::new(RwLock::new(HashMap::from([(swarm_id.to_string(), plan)])));
    // Seed both pieces of a successor wait: a live cancellation ticket and
    // the exact durable record consulted/removed by production reset code.
    let state = crate::server::usage_limit_resume::ResumeState {
        session_id: worker.to_string(),
        generation: "successor-generation".to_string(),
        resume_at: chrono::Utc::now() + chrono::Duration::minutes(10),
        quota_resumes_used: 1,
        overload_resumes_used: 0,
        kind: crate::server::usage_limit_resume::ResumeKind::UsageLimit,
        system_reminder: None,
        in_flight: false,
        transcript: None,
        ran_tools: None,
        open_calls: None,
        margin: Default::default(),
        terminal: false,
    };
    let wait_dir = crate::storage::jcode_dir().unwrap().join("provider-waits");
    std::fs::create_dir_all(&wait_dir).unwrap();
    let encoded: String = worker
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(
        wait_dir.join(format!("{encoded}.json")),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();
    let ticket = crate::server::usage_limit_resume::register_pending_resume(worker);
    let predecessor = crate::server::swarm::begin_turn_publication(worker).await;
    let held = predecessor.publish_start(futures::future::pending());
    tokio::pin!(held);
    assert!(
        futures::poll!(&mut held).is_pending(),
        "hold predecessor publication state"
    );
    let candidate =
        super::super::assigned::begin_assigned_turn_publication(worker, swarm_id, task, &plans);
    tokio::pin!(candidate);
    // A single explicit poll reaches the contended replacement and its retry
    // delay. This is an enforced interleave, not a scheduling/sleep guess.
    assert!(futures::poll!(&mut candidate).is_pending());
    {
        let mut locked = plans
            .try_write()
            .expect("candidate must release the plan lock before backing off");
        locked.get_mut(swarm_id).unwrap().items[0].assigned_to = Some("new-assignee".to_string());
    }
    // The old publication remains locked here: revalidation must reject the
    // now-stale candidate without waiting for, superseding, or resetting it.
    tokio::time::advance(Duration::from_millis(1)).await;
    assert!(candidate.await.is_none());
    assert!(
        !predecessor.cancelled.is_cancelled(),
        "stale work cannot supersede the successor publication"
    );
    assert!(crate::server::usage_limit_resume::has_pending_resume(
        worker
    ));
    assert!(
        ticket.wait(Duration::ZERO).await,
        "successor RAM ticket must remain uncancelled"
    );
    let preserved = crate::server::usage_limit_resume::pending_state(worker)
        .unwrap()
        .unwrap();
    assert_eq!(preserved.generation, state.generation);
    assert_eq!(preserved.resume_at, state.resume_at);
    assert_eq!(
        plans.read().await[swarm_id].items[0].assigned_to.as_deref(),
        Some("new-assignee")
    );
    crate::server::usage_limit_resume::cancel_pending_resume(worker);
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[tokio::test(start_paused = true)]
async fn assigned_start_blocked_on_plan_never_revives_stopped_or_terminal_member() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let home = tempfile::TempDir::new().unwrap();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    for terminal in [
        "stopped",
        "completed",
        "done",
        "suspended",
        "paused",
        "failed",
        "crashed",
        "removed",
    ] {
        let swarm_id = "blocked-start-swarm";
        let worker = format!("blocked-start-{terminal}");
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CascadeBlockedTaskProvider {
            calls: calls.clone(),
            limited: false,
        });
        let registry = Registry::new(provider.clone()).await;
        let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
        let mut worker_member = owned_member(&worker, swarm_id, "ready", "blocked-start-owner");
        worker_member.is_headless = true;
        let (tx, mut rx) = mpsc::unbounded_channel();
        worker_member.event_tx = tx;
        let members = Arc::new(RwLock::new(HashMap::from([(
            worker.clone(),
            worker_member,
        )])));
        let swarms = Arc::new(RwLock::new(HashMap::from([(
            swarm_id.to_string(),
            HashSet::from([worker.clone()]),
        )])));
        let mut item = plan_item("blocked-task", "queued", "high", &[]);
        item.assigned_to = Some(worker.clone());
        let mut plan = VersionedPlan::new();
        plan.items.push(item);
        let plans = Arc::new(RwLock::new(HashMap::from([(swarm_id.to_string(), plan)])));
        let blocked = plans.write().await;
        let predecessor = crate::server::swarm::begin_turn_publication(&worker).await;
        let runner = super::super::spawn_assigned_task_run(
            agent.clone(),
            worker.clone(),
            swarm_id.to_string(),
            "blocked-task".to_string(),
            "must not start after Stop".to_string(),
            members.clone(),
            swarms,
            plans.clone(),
            Arc::new(RwLock::new(HashMap::new())),
            Arc::new(RwLock::new(VecDeque::new())),
            Arc::new(AtomicU64::new(1)),
            broadcast::channel(256).0,
        );
        // The current-thread executor polls the runner until its first blocked
        // await. With the member lock free, owning Agent proves it has reached
        // the held plan lock after the original ready-status observation.
        let mut owns_agent = false;
        for _ in crate::server::usage_limit_resume_tests::yields() {
            if agent.try_lock().is_err() {
                owns_agent = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(owns_agent, "runner must reach the blocked assignment start");
        crate::server::swarm::cancel_session_turn_with(&worker, |_| async {
            let mut state = members.write().await;
            if terminal == "removed" {
                state.remove(&worker);
            } else {
                state.get_mut(&worker).unwrap().status = terminal.to_string();
            }
        })
        .await
        .unwrap();
        assert!(
            predecessor.cancelled.is_cancelled(),
            "actual Stop must own the old publication"
        );
        drop(blocked);
        tokio::time::timeout(Duration::from_secs(3), runner)
            .await
            .expect("stopped assigned start must finish without reaching its blocked provider")
            .unwrap();
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "{terminal} member must never call provider"
        );
        assert_eq!(plans.read().await[swarm_id].items[0].status, "queued");
        assert!(plans.read().await[swarm_id].task_progress.is_empty());
        if terminal == "removed" {
            assert!(!members.read().await.contains_key(&worker));
        } else {
            assert_eq!(members.read().await[&worker].status, terminal);
        }
        let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, ServerEvent::Done { .. })),
            "no completion publication: {events:?}"
        );
    }
    match prev_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}
