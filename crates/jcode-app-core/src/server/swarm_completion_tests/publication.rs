// Purpose: Exercise cancellation before start, during publication and after completion.
// Invariants: Register the signal before polling a turn and emit at most one interrupted terminal event.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_completion_tests/publication.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn repeated_cascade_has_one_interrupted_terminal() {
    let mut fixture = Fixture::new();
    let _publication = begin_turn_publication(&fixture.worker).await;
    let _active = crate::turn_cancel_registry::register_active_turn(
        &fixture.worker,
        jcode_agent_runtime::InterruptSignal::new(),
    );
    fixture.cancel().await;
    let stopped = cancel_spawned_descendant_turns(
        &fixture.coordinator,
        &fixture.swarm.members,
        &fixture.swarm.swarms_by_id,
        None,
        None,
        None,
    )
    .await;
    assert!(stopped.is_empty());
    assert!(matches!(
        terminal_events(&mut fixture.worker_rx).as_slice(),
        [ServerEvent::TurnStopped { .. }]
    ));
}

#[tokio::test]
async fn completed_generation_cannot_be_retroactively_cancelled() {
    let mut fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let _active =
        crate::turn_cancel_registry::register_active_turn(&fixture.worker, signal.clone());
    let tx = fixture.worker_tx().await;
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &publication,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    let stopped = cancel_spawned_descendant_turns(
        &fixture.coordinator,
        &fixture.swarm.members,
        &fixture.swarm.swarms_by_id,
        None,
        None,
        None,
    )
    .await;
    assert!(stopped.is_empty());
    assert!(!signal.is_set());
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "ready"
    );
    assert!(matches!(
        terminal_events(&mut fixture.worker_rx).as_slice(),
        [ServerEvent::Done { id: 0 }]
    ));
}

#[tokio::test]
async fn completion_waits_for_inflight_cascade_publication() {
    let mut fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let active = crate::turn_cancel_registry::register_active_turn(&fixture.worker, signal.clone());
    let tx = fixture.worker_tx().await;
    // Stop publication reaches the swarm broadcast lock after latching the
    // lease and emitting TurnStopped. Poll explicitly, without sleep/timing.
    let broadcast_gate = fixture.swarm.swarms_by_id.write().await;
    let mut cancel = Box::pin(fixture.cancel());
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while !signal.is_set() {
            assert!(futures::poll!(cancel.as_mut()).is_pending());
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancellation must reach the held publication gate");
    drop(active);
    let mut completion = Box::pin(complete(
        CompletionPath::Live,
        &fixture.worker,
        &publication,
        false,
        &tx,
        &fixture.swarm,
    ));
    assert!(futures::poll!(completion.as_mut()).is_pending());
    drop(broadcast_gate);
    cancel.await;
    completion.await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "stopped"
    );
    assert!(matches!(
        terminal_events(&mut fixture.worker_rx).as_slice(),
        [ServerEvent::TurnStopped {
            reason: TurnStopReason::Interrupted,
            ..
        }]
    ));
}

#[tokio::test]
async fn cancellation_before_signal_registration_prevents_start() {
    for path in [
        CompletionPath::Headless,
        CompletionPath::Live,
        CompletionPath::Client,
    ] {
        let mut fixture = Fixture::new();
        let publication = begin_turn_publication(&fixture.worker).await;
        assert!(!crate::turn_cancel_registry::has_active_turn(
            &fixture.worker
        ));
        fixture.cancel().await;
        publication
            .publish_start(super::super::update_member_status(
                &fixture.worker,
                "running",
                None,
                &fixture.swarm.members,
                &fixture.swarm.swarms_by_id,
                None,
                None,
                None,
            ))
            .await;
        let polled = std::sync::atomic::AtomicBool::new(false);
        let result = publication
            .run(jcode_agent_runtime::InterruptSignal::new(), async {
                polled.store(true, Ordering::SeqCst);
                Ok::<(), anyhow::Error>(())
            })
            .await;
        assert!(result.is_none());
        assert!(
            !polled.load(Ordering::SeqCst),
            "cancelled turn must never start"
        );
        let tx = fixture.worker_tx().await;
        complete(
            path,
            &fixture.worker,
            &publication,
            false,
            &tx,
            &fixture.swarm,
        )
        .await;
        assert_eq!(
            fixture.swarm.members.read().await[&fixture.worker].status,
            "stopped"
        );
        assert!(matches!(
            terminal_events(&mut fixture.worker_rx).as_slice(),
            [ServerEvent::TurnStopped {
                reason: TurnStopReason::Interrupted,
                ..
            }]
        ));
    }
}

#[tokio::test]
async fn run_registers_signal_before_polling_turn_future() {
    let fixture = Fixture::new();
    let publication = begin_turn_publication(&fixture.worker).await;
    let signal = jcode_agent_runtime::InterruptSignal::new();
    let mut turn = Box::pin(publication.run(signal.clone(), async {
        assert!(
            crate::turn_cancel_registry::active_turn_signals(&fixture.worker)
                .iter()
                .any(|registered| registered.same_instance(&signal))
        );
        signal.notified().await;
    }));
    assert!(futures::poll!(turn.as_mut()).is_pending());
    fixture.cancel().await;
    assert!(turn.await.is_some());
    assert!(!signal.is_set(), "run guard resets its signal on exit");
    assert!(!crate::turn_cancel_registry::has_active_turn(
        &fixture.worker
    ));
}
