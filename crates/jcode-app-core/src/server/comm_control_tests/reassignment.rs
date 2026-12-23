// Purpose: Transfer a stale assignment and inspect the old worker’s interrupt and notification channels.
// Invariants: Confirm plan ownership changes and both stand-down deliveries reach the displaced worker.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control_tests/reassignment.rs
// ├── crates/jcode-app-core/src/server/comm_control/task_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Takeover path: task_control reassign moves the task AND tells the displaced
/// worker to stand down (soft interrupt + DM), so it stops editing the same
/// files as its replacement.
#[tokio::test]
async fn task_control_reassign_tells_displaced_worker_to_stand_down() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let swarm_id = "swarm-reassign-stand-down";
    let (requester, holder, intruder) = ("coord", "snail", "penguin");
    let mut contested = plan_item("contested", "running_stale", "high", &[]);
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
                last_heartbeat_unix_ms: Some(unix_now_ms().saturating_sub(3_600_000)),
                ..Default::default()
            },
        );
    // Capture the displaced worker's server-event stream to observe the DM.
    let (holder_tx, mut holder_rx) = mpsc::unbounded_channel();
    swarm_members
        .write()
        .await
        .get_mut(holder)
        .expect("holder member")
        .event_tx = holder_tx;
    sessions
        .register_new(
            holder.to_string(),
            named_assignment_test_agent(holder).await,
        )
        .await
        .unwrap();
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

    handle_comm_task_control(
        93,
        requester.to_string(),
        "reassign".to_string(),
        "contested".to_string(),
        Some(intruder.to_string()),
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
            assert_eq!(task_id, "contested");
            assert_eq!(target_session, intruder);
        }
        other => panic!("reassign should re-dispatch the task, got {other:?}"),
    }

    {
        let plans = swarm_plans.read().await;
        let item = plans[swarm_id]
            .items
            .iter()
            .find(|item| item.id == "contested")
            .expect("contested task exists");
        assert_eq!(item.assigned_to.as_deref(), Some(intruder));
    }

    // The displaced worker's soft-interrupt queue carries the stand-down order.
    let stand_down = {
        let queues = soft_interrupt_queues.read().await;
        queues.get(holder).and_then(|queue| {
            queue.lock().ok().and_then(|pending| {
                pending
                    .iter()
                    .map(|msg| msg.content.clone())
                    .find(|content| content.contains("handed off"))
            })
        })
    };
    let stand_down = stand_down.expect("displaced worker must receive a stand-down soft interrupt");
    assert!(
        stand_down.contains("'contested'") && stand_down.contains("'penguin'"),
        "stand-down order must name the task and the new assignee: {stand_down}"
    );
    assert!(
        stand_down.contains("Stop working"),
        "stand-down order must tell the worker to stop: {stand_down}"
    );

    // And the DM notification reaches its event stream.
    let mut saw_dm = false;
    while let Ok(event) = holder_rx.try_recv() {
        if let ServerEvent::Notification { message, .. } = event
            && message.contains("handed off")
        {
            saw_dm = true;
        }
    }
    assert!(saw_dm, "displaced worker must receive a stand-down DM");
}
