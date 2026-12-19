// Purpose: Exercise reliable worker reports, runtime checkpoints and delayed model notifications.
// Invariants: Even a completed intervening delivery invalidates a checkpoint and concurrent publish must respect the idle fence.
// Outbound module/file tree:
// crates/jcode-base/src/bus/tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::{Bus, BusEvent};
use tokio::time::{Duration, timeout};

fn completion() -> BusEvent {
    BusEvent::SwarmAwaitCompleted(super::SwarmAwaitCompleted {
        session_id: "idle-session".into(),
        completed: true,
        summary: "finished".into(),
        notification: "accepted continuation".into(),
        notify: true,
        wake: true,
    })
}

#[tokio::test]
async fn worker_report_uses_reliable_owner_scoped_runtime_delivery() {
    let bus = Bus::new_isolated_for_tests();
    let mut receiver = bus.subscribe_runtime();
    bus.publish(BusEvent::SwarmWorkerReported(super::SwarmWorkerReported {
        session_id: "root".into(),
        worker_session_id: "worker".into(),
        notification: "ready for next chunk".into(),
    }));
    assert!(bus.runtime_delivery_checkpoint().is_none());
    let delivery = receiver.recv().await.unwrap();
    assert_eq!(delivery.event.runtime_session_id(), Some("root"));
    assert!(
        matches!(&delivery.event, BusEvent::SwarmWorkerReported(report) if report.notification == "ready for next chunk")
    );
    drop(delivery);
    assert!(bus.runtime_delivery_checkpoint().is_some());
}

#[tokio::test]
async fn runtime_delivery_fences_queued_and_delayed_continuations() {
    let bus = Bus::new_isolated_for_tests();
    let mut receiver = bus.subscribe_runtime();
    bus.publish(completion());
    assert!(
        bus.runtime_delivery_checkpoint().is_none(),
        "published but not received"
    );
    let delivery = receiver.recv().await.unwrap();
    tokio::task::yield_now().await;
    assert!(
        bus.runtime_delivery_checkpoint().is_none(),
        "received but queue delivery delayed"
    );
    let mut pending_input = Vec::new();
    if let BusEvent::SwarmAwaitCompleted(event) = &delivery.event {
        pending_input.push(event.notification.clone());
    }
    drop(delivery);
    let checkpoint = bus
        .runtime_delivery_checkpoint()
        .expect("dispatch finished");
    let snapshot = pending_input.clone();
    let fence = bus.try_runtime_delivery_idle(checkpoint).unwrap();
    assert_eq!(snapshot, ["accepted continuation"]);
    drop(fence);
}

#[tokio::test]
async fn runtime_delivery_after_checkpoint_invalidates_even_if_fully_dispatched() {
    let bus = Bus::new_isolated_for_tests();
    let mut receiver = bus.subscribe_runtime();
    let old_checkpoint = bus.runtime_delivery_checkpoint().unwrap();
    bus.publish(completion());
    drop(receiver.recv().await.unwrap());
    assert!(
        bus.try_runtime_delivery_idle(old_checkpoint).is_none(),
        "the saved queue predates this delivered completion"
    );
    let fresh_checkpoint = bus.runtime_delivery_checkpoint().unwrap();
    assert!(bus.try_runtime_delivery_idle(fresh_checkpoint).is_some());
}

#[test]
fn runtime_delivery_publication_is_atomic_with_final_exec_fence() {
    let bus = Bus::new_isolated_for_tests();
    let mut receiver = bus.subscribe_runtime();
    let checkpoint = bus.runtime_delivery_checkpoint().unwrap();
    let fence = bus.try_runtime_delivery_idle(checkpoint).unwrap();
    let (published, wait) = std::sync::mpsc::channel();
    let publisher = bus.clone();
    let task = std::thread::spawn(move || {
        publisher.publish(completion());
        published.send(()).unwrap();
    });
    assert!(wait.recv_timeout(Duration::from_millis(20)).is_err());
    drop(fence);
    wait.recv_timeout(Duration::from_secs(1)).unwrap();
    task.join().unwrap();
    assert!(bus.runtime_delivery_checkpoint().is_none());
    drop(receiver.try_recv().unwrap());
    assert!(bus.runtime_delivery_checkpoint().is_some());
}

#[tokio::test]
async fn models_updated_publishes_are_coalesced() {
    // An isolated bus: subscribing to Bus::global() here used to race
    // other tests that publish ModelsUpdated (or any event) to the global
    // bus, making the "exactly two events" assertions flaky.
    let bus = Bus::new_isolated_for_tests();
    let mut rx = bus.subscribe();

    bus.publish_models_updated();
    bus.publish_models_updated();
    bus.publish_models_updated();

    match timeout(Duration::from_secs(1), rx.recv()).await {
        Ok(Ok(BusEvent::ModelsUpdated)) => {}
        other => panic!("expected immediate ModelsUpdated event, got {other:?}"),
    }

    match timeout(Duration::from_secs(2), rx.recv()).await {
        Ok(Ok(BusEvent::ModelsUpdated)) => {}
        other => panic!("expected coalesced delayed ModelsUpdated event, got {other:?}"),
    }

    assert!(
        timeout(Duration::from_millis(300), rx.recv())
            .await
            .is_err()
    );
}
