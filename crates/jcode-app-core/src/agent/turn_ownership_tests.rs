// Purpose: Exercise exclusive admission, release and interruption of Agent turns.
// Invariants: A released reservation never admits two writers.

use super::*;

#[test]
fn user_choice_stamp_is_runtime_local_and_never_wraps() {
    let runtime = TurnOwnership::default();
    let observer = runtime.observer();
    let other = TurnOwnership::default();
    assert_eq!(observer.user_choice_revision(), 0);
    observer.record_user_choice();
    observer.record_user_choice();
    assert_eq!(observer.user_choice_revision(), 2);
    assert_eq!(other.observer().user_choice_revision(), 0);
    observer.state.lock().unwrap().user_choice_revision = u64::MAX - 1;
    observer.record_user_choice();
    observer.record_user_choice();
    assert_eq!(observer.user_choice_revision(), u64::MAX);
}

#[test]
fn ownership_is_exclusive_runtime_local_and_released_on_drop() {
    let runtime = TurnOwnership::default();
    let other = TurnOwnership::default();
    let observer = runtime.observer();
    let lease = runtime.claim().unwrap();
    let first = lease.identity().clone();
    assert_eq!(observer.active(), Some(first.clone()));
    assert!(runtime.claim().is_err());
    assert!(runtime.validate(&lease).is_ok());
    assert!(other.validate(&lease).is_err());
    let independent = other.claim().unwrap();
    assert_ne!(
        first.runtime_generation,
        independent.identity().runtime_generation
    );
    drop(lease);
    assert!(observer.active().is_none());
    let next = runtime.claim().unwrap();
    assert!(next.identity().turn_id > first.turn_id);
    assert_eq!(observer.latest_turn_id(), next.identity().turn_id);
    assert!(other.claim().is_err());
    drop(independent);
}

#[test]
fn stop_pending_at_stream_start_stays_with_that_lease() {
    let runtime = TurnOwnership::default();
    let signal = InterruptSignal::new();
    let lease = runtime.claim().unwrap();
    signal.fire();
    assert!(lease.was_interrupted(&signal));
    signal.reset();
    assert!(lease.was_interrupted(&signal));
    drop(lease);
    assert!(!runtime.claim().unwrap().was_interrupted(&signal));
}

#[test]
fn mutation_excludes_execution_without_publishing_phantom_turn() {
    let runtime = TurnOwnership::default();
    let observer = runtime.observer();
    let mutation = runtime.claim_mutation().unwrap();
    assert!(runtime.claim().is_err());
    assert!(runtime.claim_mutation().is_err());
    assert_eq!(observer.snapshot(), (0, None));
    drop(mutation);
    let turn = runtime.claim().unwrap();
    assert_eq!(turn.identity().turn_id, 1);
    assert!(runtime.claim_mutation().is_err());
    drop(turn);
    let mutation = runtime.claim_mutation().unwrap();
    assert_eq!(observer.snapshot(), (1, None));
    drop(mutation);
    assert_eq!(runtime.claim().unwrap().identity().turn_id, 2);
}

#[tokio::test]
async fn task_abort_releases_reservation() {
    let runtime = TurnOwnership::default();
    let lease = runtime.claim().unwrap();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let _lease = lease;
        ready_tx.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    ready_rx.await.unwrap();
    assert!(runtime.claim().is_err());
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(runtime.claim().is_ok());
}

#[tokio::test]
async fn release_signal_resolves_only_after_the_held_lease_drops() {
    let runtime = Arc::new(TurnOwnership::default());
    let lease = runtime.claim().unwrap();
    // A task holds the lease until told to release, mirroring a resume
    // turn that keeps its reservation while waiting for a reset.
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let held = tokio::spawn(async move {
        let _lease = lease;
        release_rx.await.unwrap();
    });

    // The signal must not resolve while the lease is still held.
    let mut wait = Box::pin(runtime.release_signal().wait());
    tokio::select! {
        biased;
        _ = &mut wait => panic!("release signal resolved while the lease was held"),
        _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
    }
    assert!(runtime.claim().is_err(), "lease still blocks a claim");

    // Once the holder drops the lease, the signal resolves and the
    // replacement can claim, exactly as the message path relies on.
    release_tx.send(()).unwrap();
    held.await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(1), wait)
        .await
        .expect("release signal must resolve after the lease drops");
    assert!(runtime.claim().is_ok(), "claim succeeds after release");
}

#[tokio::test]
async fn claim_on_release_keeps_the_gate_from_other_claimants() {
    let runtime = Arc::new(TurnOwnership::default());
    let old = runtime.claim().unwrap();
    // A rival, like the queue runner, tries to claim as the turn ends.
    let released = runtime.observer().active_released().unwrap();
    let rival_runtime = Arc::clone(&runtime);
    let rival = tokio::spawn(async move {
        released.await;
        rival_runtime.claim().is_ok()
    });
    let claim = tokio::spawn(runtime.release_signal().claim());
    tokio::task::yield_now().await;
    drop(old);
    let lease = claim.await.unwrap().unwrap();
    assert!(!rival.await.unwrap(), "the rival found the gate taken");
    drop(lease);
}

#[test]
fn mutation_publishes_its_release() {
    let runtime = TurnOwnership::default();
    let mutation = runtime.claim_mutation().unwrap();
    assert!(runtime.observer().active_released().is_some());
    drop(mutation);
    assert!(runtime.observer().active_released().is_none());
}
