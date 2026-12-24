// Purpose: Test dump sizes, view updates from the poller and recovery of a poisoned state lock.
// Invariants: A failed poll keeps the last good snapshot.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/runtime/tests.rs
// ├── crates/jcode-serverless-tui/src/demo.rs
// ├── crates/jcode-serverless-tui/src/main.rs
// ├── crates/jcode-serverless-tui/src/panels.rs
// ├── crates/jcode-serverless-tui/src/runtime.rs
// ├── external: anyhow [test]
// └── external: std [test]
use super::*;

#[test]
fn dump_dimensions_are_validated_instead_of_silently_defaulting() {
    assert_eq!(parse_dump_size("120x34").unwrap(), (120, 34));
    for invalid in ["wide", "1x", "0x24", "60x0", "-1x24", "65536x24"] {
        assert!(parse_dump_size(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn new_generations_wake_the_view_and_failed_polls_keep_last_good_data() {
    let shared = Mutex::new(DashboardState::default());
    let mut view = DashboardState {
        notice: Some("loading".into()),
        ..Default::default()
    };
    let list = view.history.clone();
    let original = Snapshot::prepare(demo_snapshot());
    assert!(!view.sync(&shared, false, None));
    assert!(view.sync(&shared, true, None));
    assert!(
        dump(&View::default(), &view, 120, 30)
            .unwrap()
            .contains("Connecting")
    );
    dashboard_lock(&shared).publish(Ok(original.clone()));
    assert!(view.sync(&shared, false, None));
    assert!(!view.sync(&shared, false, None));
    assert!(Arc::ptr_eq(view.snapshot.as_ref().unwrap(), &original));
    dashboard_lock(&shared).last_fetch_unix_s = 123;
    dashboard_lock(&shared).publish(Err(anyhow::anyhow!("timeout")));
    assert!(view.sync(&shared, false, None));
    assert_eq!(view.last_fetch_unix_s, 123);
    assert!(Arc::ptr_eq(view.snapshot.as_ref().unwrap(), &original));
    assert!(
        dump(&View::default(), &view, 120, 30)
            .unwrap()
            .contains("Stale")
    );
    dashboard_lock(&shared).publish(Ok(Snapshot::prepare(demo_snapshot())));
    assert!(view.sync(&shared, false, None));
    assert!(!Arc::ptr_eq(view.snapshot.as_ref().unwrap(), &original));
    assert!(view.last_error.is_none());
    assert!(Arc::ptr_eq(&view.history, &list));
    assert_eq!(view.notice.as_deref(), Some("loading"));
}

#[test]
fn followed_logs_continue_after_a_gateway_restart_without_repeats() {
    let line = |seq: u64, text: &str| LogLine {
        seq,
        at_unix_s: 1,
        line: text.into(),
    };
    let unseen = |last: Option<&LogLine>, ring: &[LogLine]| {
        unseen_logs(last, |after| {
            Ok(ring.iter().filter(|l| l.seq > after).cloned().collect())
        })
        .unwrap()
    };
    let old = [line(1, "a"), line(2, "b"), line(3, "c")];
    assert_eq!(unseen(None, &old), old);
    assert_eq!(unseen(Some(&old[1]), &old), [line(3, "c")]);
    assert!(unseen(Some(&old[2]), &old).is_empty());
    // The last printed line fell out of the ring, so all of it is newer.
    assert_eq!(unseen(Some(&old[0]), &old[1..]), old[1..]);

    let restarted = [line(1, "d"), line(2, "e"), line(3, "f"), line(4, "g")];
    assert!(unseen(Some(&old[2]), &[]).is_empty());
    for lines in [&restarted[..1], &restarted[..]] {
        assert_eq!(unseen(Some(&old[2]), lines), lines);
    }
}

#[test]
fn a_poisoned_dashboard_lock_keeps_the_last_snapshot_available() {
    let shared = Mutex::new(DashboardState {
        notice: None,
        gateway_url: "http://unused".into(),
        demo: true,
        snapshot: Some(Snapshot::prepare(demo_snapshot())),
        poll_count: 7,
        ..Default::default()
    });
    let _panic = std::panic::catch_unwind(|| {
        let _guard = shared.lock().unwrap();
        panic!("simulate interrupted poller update");
    });
    assert_eq!(dashboard_lock(&shared).poll_count, 7);
    assert!(dashboard_lock(&shared).last_error.is_some());
    assert!(!shared.is_poisoned());
}
