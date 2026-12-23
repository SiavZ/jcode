// Purpose: Compare fresh and expired activity when a second worker requests an assigned task.
// Invariants: Protect current work while allowing takeover after the stale window.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/reassignment.rs
// Double-assignment guard: a direct assign_task naming a node that is already
// assigned and actively worked must be rejected with an error naming the
// current assignee. Incident: run_plan dispatched a node to a spawned worker,
// and 16 seconds later an explicit `assign_task task_id=<same node>` silently
// re-assigned it to a fresh worker; both edited the same files for ~7 minutes.

async fn named_assignment_test_agent(id: &str) -> Arc<Mutex<Agent>> {
    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    Arc::new(Mutex::new(Agent::new_with_session(
        provider,
        registry,
        crate::session::Session::create_with_id(id.to_string(), None, None),
        None,
    )))
}

/// Pure guard predicate: assigned+fresh -> conflict, assigned+stale -> allow,
/// unassigned -> allow, stale/terminal statuses -> allow.
#[test]
fn active_assignment_conflict_detects_only_assigned_and_fresh_items() {
    let now = 1_000_000_u64;
    let window = 45_000_u64;
    let progress_with_heartbeat = |heartbeat: Option<u64>| crate::server::SwarmTaskProgress {
        assigned_session_id: Some("snail".to_string()),
        last_heartbeat_unix_ms: heartbeat,
        ..Default::default()
    };

    // Unassigned -> allow, regardless of progress freshness.
    assert!(
        super::active_assignment_conflict(
            "queued",
            None,
            Some(&progress_with_heartbeat(Some(now - 1_000))),
            now,
            window,
        )
        .is_none(),
        "unassigned items are always assignable"
    );

    // Assigned + fresh heartbeat -> reject, naming the assignee and age.
    let conflict = super::active_assignment_conflict(
        "running",
        Some("snail"),
        Some(&progress_with_heartbeat(Some(now - 12_000))),
        now,
        window,
    )
    .expect("assigned + fresh heartbeat must conflict");
    assert_eq!(conflict.assignee, "snail");
    assert_eq!(conflict.active_ago_ms, 12_000);
    let message = super::active_assignment_error("mem-impl-attribution", &conflict);
    assert!(
        message.contains("'mem-impl-attribution'")
            && message.contains("'snail'")
            && message.contains("12s ago")
            && message.contains("reassign"),
        "error must name the task, assignee, activity age, and takeover path: {message}"
    );

    // Assigned + queued (dispatch pending) also counts as actively worked.
    assert!(
        super::active_assignment_conflict(
            "queued",
            Some("snail"),
            Some(&progress_with_heartbeat(Some(now - 1_000))),
            now,
            window,
        )
        .is_some(),
        "a freshly queued assignment is in-flight, not reassignable"
    );

    // Assigned + heartbeat at/over the stale window -> allow (stale path).
    assert!(
        super::active_assignment_conflict(
            "running",
            Some("snail"),
            Some(&progress_with_heartbeat(Some(now - window))),
            now,
            window,
        )
        .is_none(),
        "stale assignments stay reassignable"
    );

    // Assigned with no progress record or no timestamps -> allow (treated
    // stale, mirroring refresh_swarm_task_staleness).
    assert!(
        super::active_assignment_conflict("running", Some("snail"), None, now, window).is_none()
    );
    assert!(
        super::active_assignment_conflict(
            "running",
            Some("snail"),
            Some(&progress_with_heartbeat(None)),
            now,
            window,
        )
        .is_none()
    );

    // started_at / assigned_at count as activity when no heartbeat landed yet.
    let just_assigned = crate::server::SwarmTaskProgress {
        assigned_session_id: Some("snail".to_string()),
        assigned_at_unix_ms: Some(now - 5_000),
        ..Default::default()
    };
    assert!(
        super::active_assignment_conflict(
            "queued",
            Some("snail"),
            Some(&just_assigned),
            now,
            window
        )
        .is_some(),
        "an assignment made moments ago is active even before its first heartbeat"
    );

    // running_stale and terminal statuses -> allow (existing recovery paths).
    for status in [
        "running_stale",
        "failed",
        "stopped",
        "crashed",
        "completed",
        "done",
    ] {
        assert!(
            super::active_assignment_conflict(
                status,
                Some("snail"),
                Some(&progress_with_heartbeat(Some(now - 1_000))),
                now,
                window,
            )
            .is_none(),
            "status '{status}' must not trigger the double-assignment guard"
        );
    }
}

#[allow(clippy::type_complexity)]
fn double_assign_fixture(
    swarm_id: &str,
    requester: &str,
    holder: &str,
    intruder: &str,
    contested: PlanItem,
    progress: crate::server::SwarmTaskProgress,
) -> (
    crate::server::SessionAgents,
    Arc<RwLock<HashMap<String, SwarmMember>>>,
    Arc<RwLock<HashMap<String, HashSet<String>>>>,
    Arc<RwLock<HashMap<String, VersionedPlan>>>,
    Arc<RwLock<HashMap<String, String>>>,
) {
    let swarm_members = Arc::new(RwLock::new(HashMap::from([
        (requester.to_string(), {
            let mut member = member(requester, swarm_id, "ready");
            member.role = "coordinator".to_string();
            member
        }),
        (holder.to_string(), member(holder, swarm_id, "running")),
        (intruder.to_string(), member(intruder, swarm_id, "ready")),
    ])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        HashSet::from([
            requester.to_string(),
            holder.to_string(),
            intruder.to_string(),
        ]),
    )])));
    let task_id = contested.id.clone();
    let swarm_plans = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        VersionedPlan {
            items: vec![contested],
            version: 1,
            participants: HashSet::from([requester.to_string(), holder.to_string()]),
            task_progress: HashMap::from([(task_id, progress)]),
        },
    )])));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.to_string(),
        requester.to_string(),
    )])));
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    (
        sessions,
        swarm_members,
        swarms_by_id,
        swarm_plans,
        swarm_coordinators,
    )
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as u64
}

/// Live path: explicit assign_task against an assigned-and-active node is
/// rejected and the plan keeps the original assignee.
#[tokio::test]
async fn assign_task_rejects_double_assignment_of_actively_worked_task() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let swarm_id = "swarm-double-assign";
    let (requester, holder, intruder) = ("coord", "snail", "penguin");
    let mut contested = plan_item("contested", "running", "high", &[]);
    contested.assigned_to = Some(holder.to_string());
    let (sessions, swarm_members, swarms_by_id, swarm_plans, swarm_coordinators) =
        double_assign_fixture(
            swarm_id,
            requester,
            holder,
            intruder,
            contested,
            crate::server::SwarmTaskProgress {
                assigned_session_id: Some(holder.to_string()),
                last_heartbeat_unix_ms: Some(unix_now_ms()),
                ..Default::default()
            },
        );
    sessions
        .register_new(
            intruder.to_string(),
            named_assignment_test_agent(intruder).await,
        )
        .await
        .unwrap();
    let (client_tx, mut client_rx) = mpsc::unbounded_channel();
    let soft_interrupt_queues = Arc::new(RwLock::new(HashMap::new()));
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(VecDeque::new()));
    let event_counter = Arc::new(AtomicU64::new(1));
    let (swarm_event_tx, _swarm_event_rx) = broadcast::channel(32);
    let mutation_runtime = SwarmMutationRuntime::default();

    handle_comm_assign_task(
        91,
        requester.to_string(),
        Some(intruder.to_string()),
        Some("contested".to_string()),
        None,
        &client_tx,
        &sessions,
        &soft_interrupt_queues,
        &client_connections,
        &swarm_members,
        &swarms_by_id,
        &swarm_plans,
        &swarm_coordinators,
        &event_history,
        &event_counter,
        &swarm_event_tx,
        &mutation_runtime,
    )
    .await;

    match client_rx.recv().await.expect("response") {
        ServerEvent::Error { message, .. } => {
            assert!(
                message.contains("already assigned to 'snail'"),
                "error must name the current assignee: {message}"
            );
            assert!(
                message.contains("reassign"),
                "error must point at the explicit takeover path: {message}"
            );
        }
        other => panic!("expected double-assignment rejection, got {other:?}"),
    }

    let plans = swarm_plans.read().await;
    let item = plans[swarm_id]
        .items
        .iter()
        .find(|item| item.id == "contested")
        .expect("contested task exists");
    assert_eq!(
        item.assigned_to.as_deref(),
        Some(holder),
        "rejected double assignment must not steal the task"
    );
    assert_eq!(item.status, "running", "lifecycle status untouched");
}

/// Live path: an assignment whose heartbeat is far past the stale window is
/// legitimately reassignable (dead-assignee recovery must keep working).
#[tokio::test]
async fn assign_task_allows_taking_over_stale_assignment() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let swarm_id = "swarm-double-assign-stale";
    let (requester, holder, intruder) = ("coord", "snail", "penguin");
    let mut stalled = plan_item("stalled", "queued", "high", &[]);
    stalled.assigned_to = Some(holder.to_string());
    let (sessions, swarm_members, swarms_by_id, swarm_plans, swarm_coordinators) =
        double_assign_fixture(
            swarm_id,
            requester,
            holder,
            intruder,
            stalled,
            crate::server::SwarmTaskProgress {
                assigned_session_id: Some(holder.to_string()),
                // Far beyond any configured stale window.
                last_heartbeat_unix_ms: Some(unix_now_ms().saturating_sub(3_600_000)),
                ..Default::default()
            },
        );
    sessions
        .register_new(
            intruder.to_string(),
            named_assignment_test_agent(intruder).await,
        )
        .await
        .unwrap();
    let (client_tx, mut client_rx) = mpsc::unbounded_channel();
    let soft_interrupt_queues = Arc::new(RwLock::new(HashMap::new()));
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(VecDeque::new()));
    let event_counter = Arc::new(AtomicU64::new(1));
    let (swarm_event_tx, _swarm_event_rx) = broadcast::channel(32);
    let mutation_runtime = SwarmMutationRuntime::default();

    handle_comm_assign_task(
        92,
        requester.to_string(),
        Some(intruder.to_string()),
        Some("stalled".to_string()),
        None,
        &client_tx,
        &sessions,
        &soft_interrupt_queues,
        &client_connections,
        &swarm_members,
        &swarms_by_id,
        &swarm_plans,
        &swarm_coordinators,
        &event_history,
        &event_counter,
        &swarm_event_tx,
        &mutation_runtime,
    )
    .await;

    match client_rx.recv().await.expect("response") {
        ServerEvent::CommAssignTaskResponse {
            task_id,
            target_session,
            ..
        } => {
            assert_eq!(task_id, "stalled");
            assert_eq!(target_session, intruder);
        }
        other => panic!("stale assignment takeover should succeed, got {other:?}"),
    }

    let plans = swarm_plans.read().await;
    let item = plans[swarm_id]
        .items
        .iter()
        .find(|item| item.id == "stalled")
        .expect("stalled task exists");
    assert_eq!(item.assigned_to.as_deref(), Some(intruder));
}
