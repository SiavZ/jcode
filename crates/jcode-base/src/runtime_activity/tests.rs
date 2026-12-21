// Purpose: Exercise reservations across paused waits, queued spawns, transfers and accounting failures.
// Invariants: Block conflicting admissions during upgrade and wake waiters on fence release even after poisoning.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_activity/tests.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn paused_wait_allows_upgrade_and_reacquires_before_continuing() {
    for resume in [false, true] {
        let gate = ActivityGate::default();
        let task_gate = gate.clone();
        let (waiting, ready) = tokio::sync::oneshot::channel();
        let (release, wake) = tokio::sync::oneshot::channel();
        let task = gate
            .spawn_session("paused", async move {
                let continued = wait_without_activity(async {
                    waiting.send(()).unwrap();
                    wake.await.unwrap()
                })
                .await;
                assert_eq!(continued, resume);
                if continued {
                    assert!(task_gate.try_idle().is_none());
                }
            })
            .unwrap();
        ready.await.unwrap();
        let upgrade = gate
            .try_idle()
            .expect("waiting turn must not block an idle upgrade");
        release.send(resume).unwrap();
        tokio::task::yield_now().await;
        if resume {
            assert!(!task.is_finished());
        } else {
            task.await.unwrap();
            drop(upgrade);
            continue;
        }
        drop(upgrade);
        task.await.unwrap();
        assert!(gate.try_idle().is_some());
    }
}

#[tokio::test]
async fn unscoped_wait_retains_its_original_diagnostic_origin() {
    let gate = ActivityGate::default();
    let selected = BTreeSet::new();
    let held = gate.try_enter_global().unwrap();
    let original = gate.busy_summary(&selected);
    held.scope(async {
        assert!(
            wait_without_activity(async {
                assert_eq!(gate.busy_summary(&selected), "nothing (transient)");
                true
            })
            .await
        );
        assert_eq!(gate.busy_summary(&selected), original);
    })
    .await;
    assert_eq!(gate.busy_summary(&selected), "nothing (transient)");
}

fn poison(gate: &ActivityGate) {
    let state = gate.scoped.clone();
    assert!(
        std::thread::spawn(move || {
            let _guard = state.lock().unwrap();
            panic!("simulate interrupted accounting update");
        })
        .join()
        .is_err()
    );
}

fn assert_disabled(gate: &ActivityGate) {
    assert!(gate.try_enter_global().is_err());
    assert!(gate.try_enter_session("selected").is_err());
    assert!(gate.try_idle().is_none());
    assert!(
        gate.try_idle_sessions(&BTreeSet::from(["selected".into()]))
            .is_none()
    );
}

#[test]
fn poisoned_accounting_disables_admission_and_drop_does_not_panic() {
    let gate = ActivityGate::default();
    let global = gate.try_enter_global().unwrap();
    let scoped = gate.try_enter_session("selected").unwrap();
    poison(&gate);
    assert_disabled(&gate);
    drop((global, scoped));
    assert_disabled(&gate);
}

#[tokio::test]
async fn poisoned_fence_cleanup_releases_waiters_without_admitting_work() {
    let gate = Arc::new(ActivityGate::default());
    let fence = gate
        .try_idle_sessions(&BTreeSet::from(["selected".into()]))
        .unwrap();
    let waiter_gate = gate.clone();
    let waiter = tokio::spawn(async move { waiter_gate.enter_session("selected").await });
    tokio::task::yield_now().await;
    poison(&gate);
    drop(fence);
    tokio::task::yield_now().await;
    assert!(!waiter.is_finished());
    assert_disabled(&gate);
    assert!(gate.spawn(async {}).is_none());
    waiter.abort();
    assert!(matches!(waiter.await, Err(error) if error.is_cancelled()));
}

#[test]
fn inconsistent_release_counts_fail_closed_instead_of_underflowing() {
    for owner in [None, Some("selected")] {
        let gate = ActivityGate::default();
        let reservation = gate.try_enter_owned(owner.map(str::to_owned)).unwrap();
        {
            let mut state = gate.scoped.lock().unwrap();
            state.active.clear();
            state.unknown = 0;
        }
        drop(reservation);
        assert_disabled(&gate);
    }
}

#[test]
fn overflowing_admission_counts_fail_closed() {
    let gate = ActivityGate::default();
    gate.scoped.lock().unwrap().unknown = usize::MAX;
    assert!(gate.try_enter_global().is_err());
    assert_disabled(&gate);
}

#[tokio::test]
async fn accepted_spawn_reserves_before_first_poll_and_rejects_during_upgrade() {
    let gate = ActivityGate::default();
    let (finish, wait) = tokio::sync::oneshot::channel();
    let task = gate.spawn(async move { wait.await.unwrap() }).unwrap();
    assert!(gate.try_idle().is_none());
    finish.send(()).unwrap();
    task.await.unwrap();
    let idle = gate.try_idle().unwrap();
    assert!(
        gate.spawn(async { panic!("rejected work must never poll") })
            .is_none()
    );
    drop(idle);
}

#[tokio::test]
async fn idle_upgrade_excludes_new_work_until_released() {
    let gate = ActivityGate::default();
    let idle = gate.try_idle().expect("idle runtime");
    assert!(gate.try_enter().is_err());
    assert!(gate.try_idle().is_none());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), gate.enter())
            .await
            .is_err()
    );
    drop(idle);
    assert!(gate.try_enter().is_ok());
}

#[test]
fn activity_hint_ignores_only_the_request_reservation() {
    let gate = ActivityGate::default();
    let request = gate.try_enter_session("client").unwrap();
    assert!(!gate.has_other_activity());
    for session in ["client", "worker"] {
        let _worker = gate.try_enter_session(session).unwrap();
        assert!(gate.has_other_activity());
    }
    let _global = gate.try_enter_global().unwrap();
    assert!(gate.has_other_activity());
    drop(request);
    assert!(!gate.has_other_activity());
}

#[test]
fn busy_upgrade_never_waits_or_interrupts_and_nested_work_is_safe() {
    let gate = ActivityGate::default();
    let turn = gate.try_enter().unwrap();
    assert!(gate.try_idle().is_none());
    let tool = gate.try_enter().unwrap();
    drop(turn);
    assert!(gate.try_idle().is_none(), "a tool can outlive its turn");
    drop(tool);
    assert!(gate.try_idle().is_some());
}

#[tokio::test]
async fn scoped_waiter_wakes_after_fence_release() {
    let gate = Arc::new(ActivityGate::default());
    let ids = BTreeSet::from(["selected".into()]);
    let fence = gate.try_idle_sessions(&ids).unwrap();
    let waiting_gate = gate.clone();
    let waiter = tokio::spawn(async move { waiting_gate.enter_session("selected").await });
    tokio::task::yield_now().await;
    assert!(!waiter.is_finished());
    drop(fence);
    let reservation = tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
        .await
        .unwrap()
        .unwrap();
    assert!(gate.try_idle_sessions(&ids).is_none());
    drop(reservation);
    assert!(gate.try_idle_sessions(&ids).is_some());
}

#[test]
fn scoped_transfer_excludes_selected_and_unknown_but_not_unrelated_activity() {
    let gate = ActivityGate::default();
    let selected = BTreeSet::from(["selected".into(), "worker".into()]);
    let unrelated = gate.try_enter_session("other").unwrap();
    let fence = gate.try_idle_sessions(&selected).unwrap();
    assert!(gate.try_enter_session("worker").is_err());
    assert!(gate.try_enter().is_err());
    assert!(gate.try_idle().is_none());
    assert!(gate.try_enter_session("other").is_ok());
    drop(fence);
    let worker = gate.try_enter_session("worker").unwrap();
    assert!(gate.try_idle_sessions(&selected).is_none());
    drop(worker);
    let unknown = gate.try_enter().unwrap();
    assert!(gate.try_idle_sessions(&selected).is_none());
    drop((unknown, unrelated));
    assert!(gate.try_idle().is_some());
}

#[test]
fn empty_owner_remains_globally_blocking() {
    let gate = ActivityGate::default();
    let selected = BTreeSet::from(["selected".into()]);
    for owner in ["", "   "] {
        let unknown = gate.try_enter_session(owner).unwrap();
        assert!(gate.try_idle_sessions(&selected).is_none());
        drop(unknown);
        let fence = gate.try_idle_sessions(&selected).unwrap();
        assert!(gate.try_enter_session(owner).is_err());
        drop(fence);
    }
}

#[tokio::test]
async fn detached_callbacks_inherit_session_and_reserve_before_poll() {
    let gate = Arc::new(ActivityGate::default());
    let selected = BTreeSet::from(["selected".into()]);
    let other_gate = gate.clone();
    let (child,) = gate
        .spawn_session("selected", async move {
            (other_gate.spawn(std::future::pending::<()>()).unwrap(),)
        })
        .unwrap()
        .await
        .unwrap();
    assert!(gate.try_idle_sessions(&selected).is_none());
    assert!(
        gate.try_idle_sessions(&BTreeSet::from(["other".into()]))
            .is_some()
    );
    child.abort();
    let _ = child.await;
    assert!(gate.try_idle_sessions(&selected).is_some());
}

#[test]
fn busy_summary_names_unscoped_origin_and_clears_it() {
    let gate = ActivityGate::default();
    let selected = BTreeSet::from(["a".to_owned()]);
    let held = gate.try_enter_global().unwrap();
    let summary = gate.busy_summary(&selected);
    assert!(summary.contains(concat!(file!(), ":")), "{summary}");
    drop(held);
    assert_eq!(gate.busy_summary(&selected), "nothing (transient)");
    let scoped = gate.try_enter_session("b").unwrap();
    assert!(gate.try_idle_sessions(&selected).is_some());
    drop(scoped);
}
