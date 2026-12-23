// Purpose: Exercise headless wake admission and status publication around a live turn.
// Invariants: Reject a competing reservation until the terminal status has been published.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/live_wake_tests.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn idle_live_agent_wakes_restored_headless_member_without_attachments() {
    // Regression: headless workers restored after a server restart carry a
    // closed placeholder event channel and no attachments. Wake used to refuse
    // them and fall back to a soft-interrupt queue an idle agent never drains,
    // so DM wakes silently did nothing.
    let provider: Arc<dyn Provider> = Arc::new(StreamingMockProvider::default());
    let agent = test_agent(provider).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let (closed_tx, closed_rx) = mpsc::unbounded_channel();
    drop(closed_rx);
    let mut member = attached_swarm_member(&session_id, closed_tx);
    member.is_headless = true;
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.clone(),
        member.clone(),
    )])));
    assert!(
        crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members)
            .await
            .is_some(),
        "restored headless member must stay wakeable"
    );

    // A non-headless member with no live client is still not driven.
    member.is_headless = false;
    swarm_members
        .write()
        .await
        .insert(session_id.clone(), member);
    assert!(
        crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members)
            .await
            .is_none()
    );
}

#[tokio::test]
async fn idle_live_agent_reservation_blocks_a_second_wake_until_released() {
    // Regression for #1152: the idle check used to drop its try_lock guard
    // before the turn started, so two concurrent wakes could both succeed.
    let provider: Arc<dyn Provider> = Arc::new(StreamingMockProvider::default());
    let agent = test_agent(provider).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let (member_event_tx, _member_event_rx) = mpsc::unbounded_channel();
    let member = attached_swarm_member(&session_id, member_event_tx);
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(session_id.clone(), member)])));

    let first =
        crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members).await;
    assert!(first.is_some(), "idle live session should be reservable");

    let second =
        crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members).await;
    assert!(
        second.is_none(),
        "second reservation must fail while the first guard is alive"
    );

    drop(first);
    let third =
        crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members).await;
    assert!(
        third.is_some(),
        "reservation is available again once released"
    );
}

#[tokio::test]
async fn wake_turn_holds_reservation_until_terminal_status_is_published() {
    // Greptile review on #1166: releasing the guard before the terminal status
    // write let a newer wake's `running` be overwritten by this turn's `ready`.
    let provider = Arc::new(StreamingMockProvider::default());
    provider.queue_response(vec![
        StreamEvent::TextDelta("done".to_string()),
        StreamEvent::MessageEnd { stop_reason: None },
    ]);
    let provider_dyn: Arc<dyn Provider> = provider.clone();
    let agent = test_agent(provider_dyn).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel();
    let member = attached_swarm_member(&session_id, member_event_tx);
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(session_id.clone(), member)])));
    let (swarms_by_id, event_history, event_counter, swarm_event_tx) = empty_swarm_status_state();
    let ctx = crate::server::live_turn::LiveTurnSwarmContext::new(
        &swarm_members,
        &swarms_by_id,
        &event_history,
        &event_counter,
        &swarm_event_tx,
    );

    let started = crate::server::live_turn::run_live_turn_if_idle(
        &session_id,
        "first wake",
        None,
        &sessions,
        ctx.clone(),
    )
    .await;
    assert!(started);

    // Wait for the terminal Done fanout.
    timeout(Duration::from_secs(2), async {
        loop {
            match member_event_rx.recv().await.map(unwrap_test_turn_event) {
                Some(ServerEvent::Done { .. }) => return,
                Some(_) => continue,
                None => panic!("member stream closed"),
            }
        }
    })
    .await
    .expect("wake turn should finish");

    // Whenever a second reservation succeeds, the first turn must already have
    // published its terminal status: the guard outlives the status update.
    let reacquired = timeout(Duration::from_secs(2), async {
        loop {
            if let Some(guard) =
                crate::server::live_turn::idle_live_agent(&session_id, &sessions, &swarm_members)
                    .await
            {
                return guard;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("reservation should be released after the turn");
    let status = swarm_members
        .read()
        .await
        .get(&session_id)
        .map(|m| m.status.clone());
    assert_eq!(status.as_deref(), Some("ready"));
    drop(reacquired);
}

#[tokio::test]
async fn wake_turn_tracks_member_status_and_emits_terminal_done() {
    let provider = Arc::new(StreamingMockProvider::default());
    provider.queue_response(vec![
        StreamEvent::TextDelta("Wake turn finished.".to_string()),
        StreamEvent::MessageEnd { stop_reason: None },
    ]);
    let provider_dyn: Arc<dyn Provider> = provider.clone();
    let agent = test_agent(provider_dyn).await;
    let session_id = agent.lock().await.session_id().to_string();
    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::from([(session_id.clone(), agent.clone())]),
    ));
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel();
    let mut member = attached_swarm_member(&session_id, member_event_tx);
    member.swarm_id = Some("test-swarm".to_string());
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(session_id.clone(), member)])));
    let (swarms_by_id, event_history, event_counter, swarm_event_tx) = empty_swarm_status_state();
    {
        let mut swarms = swarms_by_id.write().await;
        swarms.insert(
            "test-swarm".to_string(),
            std::collections::HashSet::from([session_id.clone()]),
        );
    }

    let started = crate::server::live_turn::run_live_turn_if_idle(
        &session_id,
        "DM from coordinator: please respond",
        Some("You received a direct swarm message.".to_string()),
        &sessions,
        crate::server::live_turn::LiveTurnSwarmContext::new(
            &swarm_members,
            &swarms_by_id,
            &event_history,
            &event_counter,
            &swarm_event_tx,
        ),
    )
    .await;
    assert!(started, "idle live session should accept the wake turn");

    // Member status must flip to running while the wake turn streams.
    let observed_running = timeout(Duration::from_secs(2), async {
        loop {
            {
                let members = swarm_members.read().await;
                if members
                    .get(&session_id)
                    .is_some_and(|member| member.status == "running")
                {
                    return true;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or(false);

    // Attached clients must see a terminal Done event so the UI can settle.
    let saw_done = timeout(Duration::from_secs(2), async {
        loop {
            match member_event_rx.recv().await.map(unwrap_test_turn_event) {
                Some(ServerEvent::Done { .. }) => return true,
                Some(_) => continue,
                None => return false,
            }
        }
    })
    .await
    .expect("wake turn should emit a terminal event promptly");
    assert!(saw_done, "wake turn must emit Done to attached clients");
    assert!(
        agent.lock().await.messages().iter().any(|message| {
            message.has_context_display_role()
                && message.content.iter().any(|block| {
                    matches!(block, crate::message::ContentBlock::Text { text, .. }
                if text.contains("DM from coordinator: please respond"))
                })
        }),
        "a server wake must remain a notice, not a user prompt"
    );
    assert!(
        observed_running,
        "member status should be running while the wake turn streams"
    );

    // After completion the member returns to ready with a completion report.
    let (final_status, report) = timeout(Duration::from_secs(2), async {
        loop {
            {
                let members = swarm_members.read().await;
                if let Some(member) = members.get(&session_id)
                    && member.status == "ready"
                {
                    return (
                        member.status.clone(),
                        member.latest_completion_report.clone(),
                    );
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("member should return to ready after the wake turn");
    assert_eq!(final_status, "ready");
    assert!(
        report.is_some_and(|report| report.contains("Wake turn finished.")),
        "completion report should capture the wake turn's assistant text"
    );
}
