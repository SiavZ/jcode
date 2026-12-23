// Purpose: Reproduce stale cached event delivery and check lock release during coordinator updates.
// Invariants: Distinguish live attachments from closed cached senders and verify interrupts do not hold the member guard.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_plan_tests/delivery.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/comm_plan_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Deterministic demonstration of SwarmPlanProposal delivery loss
/// (wiring-audit.status-proposal-ordering, bug 2).
///
/// The non-coordinator proposal path in `handle_comm_propose_plan` sends the
/// coordinator's `SwarmPlanProposal` (and its companion Notification) via the
/// raw cached `member.event_tx` with the send result discarded, instead of
/// `fanout_session_event`. The cached primary channel goes stale whenever the
/// connection that registered it drops (e.g. TUI reconnect): the member entry
/// keeps a live attachment in `event_txs`, but `event_tx` still points at the
/// closed channel. `fanout_session_event` handles exactly this by retaining
/// live `event_txs` and re-pointing `event_tx`, so a coordinator with a live
/// attachment silently loses the structured proposal event only because this
/// call site bypasses it.
///
/// The soft-interrupt fallback (queue_soft_interrupt_for_session) still fires,
/// so the coordinator gets a textual hint, but any UI driven by the
/// SwarmPlanProposal event never sees the proposal.
///
/// If this test starts failing because `live_rx` received the proposal, the
/// call site was switched to fanout delivery: update the wiring audit.
#[tokio::test]
async fn worker_proposal_is_lost_when_coordinator_cached_channel_is_closed() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let mut fx = plan_fixture("swarm-prop-lost", "coord-pl", "worker-pl");
    let coord = fx.coord.clone();
    let worker = fx.worker.clone();

    // Stale primary channel: receiver dropped before the proposal arrives.
    let (closed_tx, closed_rx) = mpsc::unbounded_channel::<ServerEvent>();
    drop(closed_rx);
    // Live attachment, as fanout_session_event would use after a reconnect.
    let (live_tx, mut live_rx) = mpsc::unbounded_channel::<ServerEvent>();
    {
        let mut members = fx.swarm_members.write().await;
        let member = members.get_mut(&coord).expect("coordinator member");
        member.event_tx = closed_tx;
        member.event_txs.insert("conn-live".to_string(), live_tx);
    }

    // Register a live soft-interrupt queue for the coordinator so the
    // fallback path is observable.
    let coord_queue: jcode_agent_runtime::SoftInterruptQueue =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    fx.soft_interrupt_queues
        .write()
        .await
        .insert(coord.clone(), coord_queue.clone());

    fx.propose(&worker, vec![plan_item("new-task", &[])]).await;

    // The proposal is stored and the proposer is acked, so nothing upstream
    // signals a failure...
    {
        let context = fx.shared_context.read().await;
        assert!(
            context
                .get(&fx.swarm_id)
                .and_then(|c| c.get(&format!("plan_proposal:{worker}")))
                .is_some(),
            "proposal should be stored for approval"
        );
    }
    let events = fx.drain_events();
    assert!(saw_done(&events), "proposer must be acked with Done");
    assert!(error_messages(&events).is_empty(), "no error surfaced");

    // ...but the coordinator's live attachment never receives the structured
    // proposal event (or its notification): both went to the closed cached
    // channel and the Err was discarded.
    let mut delivered = Vec::new();
    while let Ok(event) = live_rx.try_recv() {
        delivered.push(event);
    }
    assert!(
        !delivered
            .iter()
            .any(|event| matches!(event, ServerEvent::SwarmPlanProposal { .. })),
        "expected SwarmPlanProposal to be silently lost on the closed cached \
         channel; receiving it here means the call site now uses fanout \
         delivery (update the wiring audit): {delivered:?}"
    );
    assert!(
        delivered.is_empty(),
        "no event at all should reach the live attachment via this path: {delivered:?}"
    );

    // The soft-interrupt fallback still fires, so the coordinator gets a
    // textual hint about the proposal even though the event was lost.
    let pending = coord_queue.lock().expect("coordinator interrupt queue");
    assert_eq!(
        pending.len(),
        1,
        "soft-interrupt fallback should queue once"
    );
    assert!(
        pending[0].content.contains("Plan proposal from")
            && pending[0]
                .content
                .contains(&format!("plan_proposal:{worker}")),
        "fallback text should reference the stored proposal key: {}",
        pending[0].content
    );
}

/// Pins the delivery gap for the coordinator direct-update path
/// (wiring-audit.raw-event-tx-delivery-audit), the representative lossy site
/// OUTSIDE the proposal path: `handle_comm_propose_plan`'s
/// coordinator-direct-update branch sends the "Plan updated by ..."
/// Notification to each participant via the raw cached `member.event_tx`
/// (comm_plan.rs ~144), and `broadcast_swarm_plan` sends the SwarmPlan event
/// the same way (swarm.rs ~781). Neither routes through
/// `fanout_session_event` (state.rs), which retains live `event_txs` and
/// re-points the stale cached channel, so after a reattach rotates channels
/// both structured events are silently dropped even though a live attachment
/// exists. Only the soft-interrupt text fallback survives.
///
/// If a production fix routes these sites through fanout delivery, the
/// "lost" assertions below start failing: flip them to assert delivery.
#[tokio::test]
async fn direct_update_notification_is_lost_on_stale_cached_event_tx() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let mut fx = plan_fixture("swarm-plan-stale-tx", "coord-st", "worker-st");
    let coord = fx.coord.clone();
    let worker = fx.worker.clone();

    // Rig the worker like a member whose cached channel went stale while a
    // live attachment exists: `event_tx` closed (receiver dropped), while
    // `event_txs` holds one live connection.
    let (live_tx, mut live_rx) = mpsc::unbounded_channel::<ServerEvent>();
    {
        let mut members = fx.swarm_members.write().await;
        let member = members.get_mut(&worker).expect("worker member");
        let (stale_tx, stale_rx) = mpsc::unbounded_channel::<ServerEvent>();
        drop(stale_rx);
        member.event_tx = stale_tx;
        member.event_txs.insert("conn-live".to_string(), live_tx);
    }

    // Register a soft-interrupt queue for the worker so the fallback this
    // site does have is observable.
    let interrupt_queue: jcode_agent_runtime::SoftInterruptQueue =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    fx.soft_interrupt_queues
        .write()
        .await
        .insert(worker.clone(), interrupt_queue.clone());

    // A coordinator direct update assigning an item to the worker makes the
    // worker a plan participant, so the notify loop targets it.
    let mut item = plan_item("a", &[]);
    item.assigned_to = Some(worker.clone());
    fx.propose(&coord, vec![item]).await;

    let events = fx.drain_events();
    assert!(saw_done(&events), "direct update should ack: {events:?}");

    // Lossy pin: neither the "Plan updated" Notification (comm_plan.rs raw
    // send) nor the SwarmPlan broadcast (swarm.rs raw send) reached the live
    // attachment. Both went to the closed cached channel.
    let mut delivered = Vec::new();
    while let Ok(event) = live_rx.try_recv() {
        delivered.push(event);
    }
    assert!(
        delivered.is_empty(),
        "raw event_tx sends currently bypass live event_txs attachments; if \
         events now arrive here, the delivery gap was fixed - update this \
         test and the wiring audit: {delivered:?}"
    );

    // The fallback that does exist for this site: the plan-update text was
    // queued as a soft interrupt, so a live agent still learns of the change
    // even though the structured UI events were dropped.
    {
        let pending = interrupt_queue.lock().expect("queue lock");
        assert_eq!(pending.len(), 1, "soft-interrupt fallback should fire");
        assert!(
            pending[0].content.contains("Plan updated"),
            "unexpected fallback content: {}",
            pending[0].content
        );
    }

    // Contrast: identical member state routed through fanout_session_event
    // recovers from the stale cached channel and reaches the live attachment.
    let delivered = crate::server::fanout_session_event(
        &fx.swarm_members,
        &worker,
        ServerEvent::Done { id: 99 },
    )
    .await;
    assert_eq!(delivered, 1, "fanout must rotate onto the live attachment");
    assert!(
        matches!(live_rx.try_recv(), Ok(ServerEvent::Done { id: 99 })),
        "fanout-delivered event should arrive on the live attachment"
    );
}

#[tokio::test]
async fn coordinator_plan_update_releases_member_guard_before_queueing_interrupts() {
    let (_env, _runtime) = RuntimeEnvGuard::new();
    let fixture = plan_fixture("swarm-lock", "coord", "worker");
    let mut item = plan_item("a", &[]);
    item.assigned_to = Some(fixture.worker.clone());

    // Park the handler inside queue_soft_interrupt_for_session.
    let queues = fixture.soft_interrupt_queues.write().await;
    let update = fixture.propose(&fixture.coord, vec![item]);
    tokio::pin!(update);
    let wait = std::time::Duration::from_millis(50);
    assert!(tokio::time::timeout(wait, &mut update).await.is_err());

    let members = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        fixture.swarm_members.write(),
    )
    .await
    .expect("plan update must not hold swarm_members while queueing interrupts");
    drop(members);
    drop(queues);
    update.await;
}
