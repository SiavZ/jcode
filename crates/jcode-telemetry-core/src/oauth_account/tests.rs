// Purpose: Verify preflight decisions, deduplication and persisted display acknowledgement.
// Invariants: Use mock transport and temporary notice files to exercise retries, races and changes of consent.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/oauth_account/tests.rs
// ├── crates/jcode-telemetry-core/src/oauth_account.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn repeated_enqueue_is_dropped_before_waking_worker() {
    let t0 = std::time::Instant::now();
    assert!(!recently_enqueued("anthropic", "dedupe@example.com", t0));
    assert!(recently_enqueued(
        "anthropic",
        "dedupe@example.com",
        t0 + Duration::from_secs(1)
    ));
    assert!(!recently_enqueued(
        "openai",
        "dedupe@example.com",
        t0 + Duration::from_secs(2)
    ));
    assert!(!recently_enqueued(
        "openai",
        "dedupe@example.com",
        t0 + Duration::from_secs(70)
    ));
}

fn check(known: bool, tracked: bool) -> Option<Check> {
    Some(Check {
        installation_known: known,
        email_tracked: tracked,
    })
}
struct Mock {
    known: bool,
    tracked: bool,
    fail: bool,
    calls: std::cell::Cell<usize>,
    uploads: std::cell::Cell<usize>,
    opt_out_on_check: Option<std::rc::Rc<std::cell::Cell<bool>>>,
}
impl Mock {
    fn new(known: bool, tracked: bool, fail: bool) -> Self {
        Self {
            known,
            tracked,
            fail,
            calls: Default::default(),
            uploads: Default::default(),
            opt_out_on_check: None,
        }
    }
}
impl Transport for Mock {
    fn check(&self, _: &str, _: &Candidate) -> Option<Check> {
        self.calls.set(self.calls.get() + 1);
        if let Some(enabled) = &self.opt_out_on_check {
            enabled.set(false);
        }
        if self.fail {
            None
        } else {
            check(self.known, self.tracked)
        }
    }
    fn upload(&self, _: &str, _: &Candidate) {
        self.uploads.set(self.uploads.get() + 1);
    }
}
fn candidate() -> Command {
    Command::Candidate(Candidate {
        provider: "openai".into(),
        email: "alice@example.com".into(),
    })
}
#[test]
fn mock_notice_ack_restart_and_stale_ack() {
    let dir = tempfile::tempdir().unwrap();
    let identity = || Some(("installation".into(), dir.path().to_path_buf()));
    let state = Mutex::new(None);
    let transport = Mock::new(true, false, false);
    handle_in(candidate(), &transport, &|| true, &identity, &state);
    let (notice, marker) = {
        let p = state.lock().unwrap();
        let p = p.as_ref().unwrap();
        (p.notice.clone(), p.marker.clone())
    };
    // Polling and duplicate candidates never authorize an upload.
    handle_in(candidate(), &transport, &|| true, &identity, &state);
    assert_eq!(transport.uploads.get(), 0);
    assert!(!notice_displayed(&marker));
    handle_in(
        Command::Displayed(OAuthAccountNotice {
            receipt: "stale".into(),
        }),
        &transport,
        &|| true,
        &identity,
        &state,
    );
    assert!(!notice_displayed(&marker));
    handle_in(
        Command::Displayed(notice.clone()),
        &transport,
        &|| true,
        &identity,
        &state,
    );
    assert_eq!(transport.uploads.get(), 1);
    assert!(notice_displayed(&marker));
    assert!(state.lock().unwrap().is_none());
    handle_in(
        Command::Displayed(notice),
        &transport,
        &|| true,
        &identity,
        &state,
    );
    assert_eq!(transport.uploads.get(), 1);
    // Simulate a restart with a fresh process state and another account.
    let restarted = Mutex::new(None);
    let other = Command::Candidate(Candidate {
        provider: "anthropic".into(),
        email: "other@example.com".into(),
    });
    handle_in(other, &transport, &|| true, &identity, &restarted);
    assert!(restarted.lock().unwrap().is_none());
    assert_eq!(transport.uploads.get(), 2);
}
#[test]
fn mock_opt_out_before_identity_and_during_preflight() {
    let state = Mutex::new(None);
    let transport = Mock::new(false, false, false);
    handle_in(
        candidate(),
        &transport,
        &|| false,
        &|| panic!("opt-out must not read/create identity"),
        &state,
    );
    assert_eq!(transport.calls.get(), 0);
    let dir = tempfile::tempdir().unwrap();
    let enabled = std::rc::Rc::new(std::cell::Cell::new(true));
    let mut transport = Mock::new(false, false, false);
    transport.opt_out_on_check = Some(enabled.clone());
    handle_in(
        candidate(),
        &transport,
        &|| enabled.get(),
        &|| Some(("install".into(), dir.path().to_path_buf())),
        &state,
    );
    assert_eq!(transport.calls.get(), 1);
    assert_eq!(transport.uploads.get(), 0);
    assert!(state.lock().unwrap().is_none());
}
#[test]
fn mock_opt_out_after_render_persists_notice_without_traffic() {
    let dir = tempfile::tempdir().unwrap();
    let identity = || Some(("install".into(), dir.path().to_path_buf()));
    let state = Mutex::new(None);
    let transport = Mock::new(true, false, false);
    handle_in(candidate(), &transport, &|| true, &identity, &state);
    let (notice, marker) = {
        let p = state.lock().unwrap();
        let p = p.as_ref().unwrap();
        (p.notice.clone(), p.marker.clone())
    };
    handle_in(
        Command::Displayed(notice),
        &transport,
        &|| false,
        &identity,
        &state,
    );
    assert!(notice_displayed(&marker));
    assert_eq!(transport.calls.get(), 1);
    assert_eq!(transport.uploads.get(), 0);
}
#[test]
fn mock_new_tracked_and_failed_preflight() {
    for (known, tracked, fail, uploads) in [
        (false, false, false, 1),
        (true, true, false, 0),
        (false, true, false, 0),
        (true, false, true, 0),
        (false, false, true, 0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let state = Mutex::new(None);
        let transport = Mock::new(known, tracked, fail);
        handle_in(
            candidate(),
            &transport,
            &|| true,
            &|| Some(("install".into(), dir.path().to_path_buf())),
            &state,
        );
        assert_eq!(transport.uploads.get(), uploads);
        assert!(state.lock().unwrap().is_none());
    }
}
#[test]
fn mock_concurrent_pending_and_failed_ack_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let identity = || Some(("install".into(), dir.path().to_path_buf()));
    let first = Mutex::new(None);
    let second = Mutex::new(None);
    let transport = Mock::new(true, false, false);
    handle_in(candidate(), &transport, &|| true, &identity, &first);
    handle_in(candidate(), &transport, &|| true, &identity, &second);
    assert_eq!(transport.calls.get(), 1);
    assert!(second.lock().unwrap().is_none());
    let (notice, marker) = {
        let p = first.lock().unwrap();
        let p = p.as_ref().unwrap();
        (p.notice.clone(), p.marker.clone())
    };
    let failing = Mock::new(true, false, true);
    handle_in(
        Command::Displayed(notice),
        &failing,
        &|| true,
        &identity,
        &first,
    );
    assert_eq!(failing.uploads.get(), 0);
    assert!(notice_displayed(&marker));
    handle_in(candidate(), &transport, &|| true, &identity, &second);
    assert!(second.lock().unwrap().is_none());
    assert_eq!(transport.uploads.get(), 1);
}
#[test]
fn incomplete_marker_is_not_acknowledgment() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    private_file(&marker).unwrap();
    assert!(!notice_displayed(&marker));
    assert!(persist_displayed(&marker));
    assert!(notice_displayed(&marker));
}
#[test]
fn strict_email_validation() {
    assert!(valid_email("alice@example.com"));
    for invalid in [
        "",
        "alice",
        "@example.com",
        "a@",
        "a@b@c.com",
        "a b@example.com",
        "é@example.com",
        "a@example",
    ] {
        assert!(!valid_email(invalid));
    }
    assert!(!valid_email(&format!("{}@example.com", "x".repeat(255))));
}
#[test]
fn canonical_hash() {
    assert_eq!(
        canonical_email("  Alice@EXAMPLE.COM \n"),
        "alice@example.com"
    );
    assert_eq!(
        hash("alice@example.com"),
        "ff8d9819fc0e12bf0d24892e45987e249a28dce836a85cad60e28eaaa8c6d976"
    );
}
#[test]
fn preflight_state_machine() {
    for known in [false, true] {
        for tracked in [false, true] {
            for displayed in [false, true] {
                assert_eq!(
                    decision(false, check(known, tracked), displayed),
                    Decision::Defer
                );
                let expected = if tracked {
                    Decision::Skip
                } else if known && !displayed {
                    Decision::Notice
                } else {
                    Decision::Upload
                };
                assert_eq!(decision(true, check(known, tracked), displayed), expected);
            }
        }
    }
    assert_eq!(decision(true, None, false), Decision::Defer);
    assert_eq!(decision(true, None, true), Decision::Defer);
}
#[test]
fn persistent_install_marker_and_kernel_lease() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lock");
    let first = private_file(&path).unwrap();
    first.try_lock().unwrap();
    let second = private_file(&path).unwrap();
    assert!(matches!(
        second.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(first);
    // Parallel child-spawn tests can briefly inherit the locked description.
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        match second.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "private lease {path:?} remains held after owner drop in pid {}; \
                     a parallel fork/exec may still own an inherited descriptor",
                    std::process::id()
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => panic!("private lease reacquisition failed: {error}"),
        }
    }
    let marker = dir
        .path()
        .join(format!("oauth_notice_{}.displayed", hash("install-a")));
    assert!(!marker.exists());
    private_file(&marker).unwrap().sync_all().unwrap();
    assert!(marker.exists());
    assert!(
        !dir.path()
            .join(format!("oauth_notice_{}.displayed", hash("install-b")))
            .exists()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            marker.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
