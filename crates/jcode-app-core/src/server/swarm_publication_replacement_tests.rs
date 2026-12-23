// Purpose: Race captured and simultaneous replacement publications under registry contention.
// Invariants: An old generation cannot cancel its successor and unrelated sessions remain available.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_publication_replacement_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_completion_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_turn_cancel.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn captured_old_publication_cannot_cancel_successor() {
    let mut fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let old_signal = jcode_agent_runtime::InterruptSignal::new();
    let _old_active =
        crate::turn_cancel_registry::register_active_turn(&fixture.worker, old_signal.clone());
    let state_gate = old.state.lock().await;
    let registry_gate = super::super::TURN_PUBLICATIONS.get().unwrap().lock().await;
    let mut begin = Box::pin(begin_turn_publication(&fixture.worker));
    assert!(futures::poll!(begin.as_mut()).is_pending());
    let mut cancel = Box::pin(cancel_spawned_descendant_turns(
        &fixture.coordinator,
        &fixture.swarm.members,
        &fixture.swarm.swarms_by_id,
        None,
        None,
        None,
    ));
    assert!(futures::poll!(cancel.as_mut()).is_pending());
    drop(registry_gate);
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        futures::future::poll_fn(|cx| {
            assert!(std::future::Future::poll(begin.as_mut(), cx).is_pending());
            assert!(std::future::Future::poll(cancel.as_mut(), cx).is_pending());
            // This test and each pending operation own one old Arc. Both
            // operations have passed the registry and reached its state gate.
            if Arc::strong_count(&old) == 3 {
                std::task::Poll::Ready(())
            } else {
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }
        }),
    )
    .await
    .expect("begin and cancel must both capture the old publication");
    drop(state_gate);
    let successor = begin.await;
    let successor_signal = jcode_agent_runtime::InterruptSignal::new();
    let _successor_active = crate::turn_cancel_registry::register_active_turn(
        &fixture.worker,
        successor_signal.clone(),
    );
    assert!(cancel.await.is_empty());
    assert!(!old_signal.is_set());
    assert!(!successor_signal.is_set());
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "running"
    );
    assert!(terminal_events(&mut fixture.worker_rx).is_empty());
    let tx = fixture.worker_tx().await;
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &successor,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    assert_eq!(
        fixture.swarm.members.read().await[&fixture.worker].status,
        "ready"
    );
}

#[tokio::test]
async fn waiting_replacement_does_not_lock_unrelated_registry_entries() {
    let fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let state_gate = old.state.lock().await;
    let mut replacement = Box::pin(begin_turn_publication(&fixture.worker));
    assert!(futures::poll!(replacement.as_mut()).is_pending());
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::select! {
            biased;
            _ = &mut replacement => panic!("replacement must wait for the turn lock"),
            _ = begin_turn_publication(&fixture.stranger) => {}
        }
    })
    .await
    .expect("registry lock must not span the per-turn wait");
    drop(state_gate);
    replacement.await;
}

#[tokio::test]
async fn simultaneous_replacements_leave_one_terminal_owner() {
    let mut fixture = Fixture::new();
    let old = begin_turn_publication(&fixture.worker).await;
    let state_gate = old.state.lock().await;
    // Force both initial polls to stop at the registry, not the turn lock.
    let registry_gate = super::super::TURN_PUBLICATIONS.get().unwrap().lock().await;
    let mut first = Box::pin(begin_turn_publication(&fixture.worker));
    let mut second = Box::pin(begin_turn_publication(&fixture.worker));
    assert!(futures::poll!(first.as_mut()).is_pending());
    assert!(futures::poll!(second.as_mut()).is_pending());
    drop(registry_gate);
    drop(state_gate);
    // Sequential awaits can strand the other's queued registry waiter.
    let (first, second) = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        tokio::join!(first, second)
    })
    .await
    .expect("both replacement futures must progress under registry contention");
    let tx = fixture.worker_tx().await;
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &old,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &first,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    assert!(terminal_events(&mut fixture.worker_rx).is_empty());
    complete(
        CompletionPath::Live,
        &fixture.worker,
        &second,
        false,
        &tx,
        &fixture.swarm,
    )
    .await;
    assert!(matches!(
        terminal_events(&mut fixture.worker_rx).as_slice(),
        [ServerEvent::Done { id: 0 }]
    ));
}
