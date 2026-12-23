// Purpose: Race cancel reset against a newer cancellation and inject enqueue or cancellation storage failures.
// Invariants: Honor cancellation epochs, preserve image payloads and never confirm a receipt or verdict after failed persistence.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_tests/interrupt_failures.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Regression for issue #428: the detached-turn cancel path schedules a
/// deferred reset of the shared stop signal. That reset must be epoch-guarded:
/// if a newer cancel fires during the reset window (rapid repeated Esc), the
/// stale timer must not clear it, otherwise the running turn never observes
/// the interrupt and keeps generating.
#[tokio::test]
async fn deferred_cancel_reset_does_not_erase_newer_cancel() {
    let soft_interrupt_queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let stop_signal = InterruptSignal::new();
    let control = SessionControlHandle::cancel_only(
        "session_detached_cancel_race",
        Arc::clone(&soft_interrupt_queue),
        stop_signal.clone(),
    );
    // A turn owned by another connection is what makes this the signalling
    // path rather than the idle no-op; see the sibling test.
    let _active_turn = crate::turn_cancel_registry::register_active_turn(
        "session_detached_cancel_race",
        InterruptSignal::new(),
    );
    let (client_event_tx, _client_event_rx) = mpsc::unbounded_channel::<ServerEvent>();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);

    let cancel_via_no_task_path = async |request_id: u64| {
        let mut client_is_processing = true;
        let mut message_id = Some(request_id);
        let mut session_id = Some("session_detached_cancel_race".to_string());
        let mut task = None;
        cancel_processing_message(
            &mut ProcessingState {
                client_is_processing: &mut client_is_processing,
                message_id: &mut message_id,
                session_id: &mut session_id,
                task: &mut task,
            },
            &control,
            &client_event_tx,
            &SwarmStatusRefs {
                members: &swarm_members,
                swarms_by_id: &swarms_by_id,
                event_history: &event_history,
                event_counter: &event_counter,
                event_tx: &swarm_event_tx,
            },
            Some(request_id),
            None,
            None,
        )
        .await;
    };

    // First Esc: fires the signal and schedules a 500ms deferred reset.
    cancel_via_no_task_path(1).await;
    assert!(stop_signal.is_set());

    // 400ms later the user presses Esc again (turn still hasn't stopped).
    tokio::time::sleep(Duration::from_millis(400)).await;
    cancel_via_no_task_path(2).await;
    assert!(stop_signal.is_set());

    // The first press's timer expires now. It must NOT clear the second
    // press's still-unobserved cancel.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        stop_signal.is_set(),
        "stale deferred reset erased a newer cancel (issue #428)"
    );

    // The second press's own timer may still clear it afterwards.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(
        !stop_signal.is_set(),
        "the newest cancel's deferred reset should eventually clear the flag"
    );
}

#[test]
fn soft_interrupt_enqueue_failure_returns_error_without_a_receipt_ack() {
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control = SessionControlHandle::cancel_only(
        "failed-image-enqueue",
        queue.clone(),
        InterruptSignal::new(),
    );
    assert!(
        std::panic::catch_unwind(|| {
            let _guard = queue.lock().unwrap();
            panic!("poison the test queue");
        })
        .is_err()
    );
    let (tx, mut events) = mpsc::unbounded_channel();
    crate::server::client_lifecycle::client_processing::queue_soft_interrupt(
        301,
        String::new(),
        vec![("image/png".into(), "ZmFrZQ==".into())],
        false,
        false,
        Some("image-client".into()),
        &control,
        &tx,
    );
    assert!(
        matches!(
            events.try_recv().unwrap(),
            ServerEvent::Error { id: 301, .. }
        ),
        "failed image enqueue must not be acknowledged"
    );
    assert!(events.try_recv().is_err());
}

#[test]
fn image_only_soft_interrupt_receipt_preserves_payload_and_cancellable_id() {
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control =
        SessionControlHandle::cancel_only("image-enqueue", queue.clone(), InterruptSignal::new());
    let (tx, mut events) = mpsc::unbounded_channel();
    let images = vec![("image/png".into(), "ZmFrZQ==".into())];
    crate::server::client_lifecycle::client_processing::queue_soft_interrupt(
        302,
        String::new(),
        images.clone(),
        false,
        false,
        Some("image-client".into()),
        &control,
        &tx,
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        ServerEvent::Ack { id: 302 }
    ));
    {
        let pending = queue.lock().unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].content.is_empty());
        assert_eq!(pending[0].images, images);
        assert_eq!(pending[0].client_id.as_deref(), Some("image-client"));
    }
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    crate::soft_interrupt_store::append("image-enqueue", queue.lock().unwrap()[0].clone()).unwrap();
    crate::server::client_lifecycle::client_processing::cancel_soft_interrupts_by_id(
        303,
        "image-enqueue",
        &["image-client".into()],
        &control,
        &tx,
    );
    assert!(
        matches!(events.try_recv().unwrap(), ServerEvent::SoftInterruptsCancelled { id: 303, cancelled, not_queued } if cancelled == ["image-client"] && not_queued.is_empty())
    );
    assert!(queue.lock().unwrap().is_empty());
    assert!(
        crate::soft_interrupt_store::load("image-enqueue")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn soft_interrupt_cancel_failure_never_claims_ids_were_injected_or_unknown() {
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control = SessionControlHandle::cancel_only(
        "failed-image-cancel",
        queue.clone(),
        InterruptSignal::new(),
    );
    assert!(control.queue_soft_interrupt_with_id(
        String::new(),
        vec![("image/png".into(), "ZmFrZQ==".into())],
        false,
        SoftInterruptSource::User,
        Some("held-image".into())
    ));
    assert!(
        std::panic::catch_unwind(|| {
            let _guard = queue.lock().unwrap();
            panic!("poison the test queue");
        })
        .is_err()
    );
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let (tx, mut events) = mpsc::unbounded_channel();
    crate::server::client_lifecycle::client_processing::cancel_soft_interrupts_by_id(
        304,
        "failed-image-cancel",
        &["held-image".into()],
        &control,
        &tx,
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        ServerEvent::Error { id: 304, .. }
    ));
    assert_eq!(queue.lock().unwrap_err().into_inner().len(), 1);
    assert!(events.try_recv().is_err());
    crate::server::client_lifecycle::client_processing::clear_soft_interrupts(
        305,
        "failed-image-cancel",
        &control,
        &tx,
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        ServerEvent::Error { id: 305, .. }
    ));
}

#[test]
fn soft_interrupt_persisted_cancel_failure_returns_error_without_a_verdict() {
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    let home = crate::storage::jcode_dir().unwrap();
    let pending = home.join("pending-soft-interrupts/failed-persisted-cancel.json");
    std::fs::create_dir_all(&pending).unwrap();
    let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
    let control = SessionControlHandle::cancel_only(
        "failed-persisted-cancel",
        queue.clone(),
        InterruptSignal::new(),
    );
    assert!(control.queue_soft_interrupt_with_id(
        String::new(),
        vec![("image/png".into(), "ZmFrZQ==".into())],
        false,
        SoftInterruptSource::User,
        Some("held-image".into()),
    ));
    let (tx, mut events) = mpsc::unbounded_channel();
    crate::server::client_lifecycle::client_processing::cancel_soft_interrupts_by_id(
        306,
        "failed-persisted-cancel",
        &["held-image".into()],
        &control,
        &tx,
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        ServerEvent::Error { id: 306, .. }
    ));
    assert!(events.try_recv().is_err());
    crate::server::client_lifecycle::client_processing::clear_soft_interrupts(
        307,
        "failed-persisted-cancel",
        &control,
        &tx,
    );
    assert!(matches!(
        events.try_recv().unwrap(),
        ServerEvent::Error { id: 307, .. }
    ));
    assert!(pending.is_dir());
    assert_eq!(
        queue.lock().unwrap().len(),
        1,
        "failed cancellation must retain live input"
    );
}

#[cfg(unix)]
#[test]
fn unreadable_store_never_confirms_a_live_or_persisted_cancel() {
    use std::os::unix::fs::PermissionsExt;
    if jcode_sys::geteuid() == 0 {
        eprintln!("permission-denial fixture skipped: root bypasses directory permissions");
        return;
    }
    let _lock = crate::storage::lock_test_env();
    let _env = IsolatedReloadRecoveryEnv::new();
    for (live, clear_all) in [(false, false), (true, false), (false, true), (true, true)] {
        let session = format!("unreadable-cancel-{live}-{clear_all}");
        let queue = Arc::new(std::sync::Mutex::new(Vec::new()));
        let control =
            SessionControlHandle::cancel_only(&session, queue.clone(), InterruptSignal::new());
        assert!(control.queue_soft_interrupt_with_id(
            String::new(),
            vec![("image/png".into(), "ZmFrZQ==".into())],
            false,
            SoftInterruptSource::User,
            Some("held-image".into())
        ));
        crate::soft_interrupt_store::append(&session, queue.lock().unwrap()[0].clone()).unwrap();
        if !live {
            queue.lock().unwrap().clear();
        }
        let parent = crate::storage::jcode_dir()
            .unwrap()
            .join("pending-soft-interrupts");
        let permissions = std::fs::metadata(&parent).unwrap().permissions();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o000)).unwrap();
        let (tx, mut events) = mpsc::unbounded_channel();
        if clear_all {
            crate::server::client_lifecycle::client_processing::clear_soft_interrupts(
                308, &session, &control, &tx,
            );
        } else {
            crate::server::client_lifecycle::client_processing::cancel_soft_interrupts_by_id(
                308,
                &session,
                &["held-image".into()],
                &control,
                &tx,
            );
        }
        std::fs::set_permissions(&parent, permissions).unwrap();
        assert!(
            matches!(
                events.try_recv().unwrap(),
                ServerEvent::Error { id: 308, .. }
            ),
            "live={live} clear_all={clear_all}"
        );
        assert_eq!(queue.lock().unwrap().len(), usize::from(live));
        assert_eq!(
            crate::soft_interrupt_store::load(&session).unwrap().len(),
            1
        );
    }
}
