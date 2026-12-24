// Purpose: Check model wakes for worker reports and restart notices with and without attached clients.
// Invariants: Concurrent reconnects queue one notice. A pending recovery suppresses a premature warning.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/salvage.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn worker_report_publishes_one_owner_wake_without_explicit_await() {
    let mut bus = crate::bus::Bus::global().subscribe();
    let owner_id = "report-wake-owner";
    let worker_id = "report-wake-worker";
    let (mut owner, _owner_rx) = swarm_member(owner_id, "coordinator", false);
    owner.status = "ready".into();
    let (mut worker, _worker_rx) = swarm_member(worker_id, "agent", true);
    worker.status = "running".into();
    worker.report_back_to_session_id = Some(owner_id.into());
    let members = Arc::new(RwLock::new(HashMap::from([
        (owner_id.into(), owner),
        (worker_id.into(), worker),
    ])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".into(),
        HashSet::from([owner_id.into(), worker_id.into()]),
    )])));
    for _ in 0..2 {
        update_member_status_with_report(
            worker_id,
            "ready",
            None,
            Some("Executable tests added.".into()),
            &members,
            &swarms,
            None,
            None,
            None,
        )
        .await;
    }
    let mut reports = Vec::new();
    while let Ok(event) = bus.try_recv() {
        if let crate::bus::BusEvent::SwarmWorkerReported(report) = event
            && report.worker_session_id == worker_id
        {
            reports.push(report);
        }
    }
    assert_eq!(
        reports.len(),
        1,
        "unchanged ready status must not generate wake loops"
    );
    assert_eq!(reports[0].session_id, owner_id);
    assert!(reports[0].notification.contains("Executable tests added."));
    members.write().await.get_mut(worker_id).unwrap().status = "running".into();
    update_member_status(
        worker_id, "stopped", None, &members, &swarms, None, None, None,
    )
    .await;
    while let Ok(event) = bus.try_recv() {
        assert!(
            !matches!(event, crate::bus::BusEvent::SwarmWorkerReported(report) if report.worker_session_id == worker_id),
            "cancellation must not restart coordination"
        );
    }
}

#[tokio::test]
async fn owner_is_notified_once_of_idle_headless_workers_stopped_by_restart() {
    // Issue #1651: an idle headless worker loads as stopped after a restart
    // and has no re-attach path. Its owner must hear about it once.
    let note = crate::server::swarm_persistence::IDLE_WORKER_NOT_RESTORED_NOTE;
    let (coord, mut coord_rx) = swarm_member("coord", "coordinator", false);
    let (mut butterfly, _rx1) = swarm_member("butterfly", "agent", true);
    butterfly.status = "stopped".to_string();
    butterfly.detail = Some(note.to_string());
    butterfly.report_back_to_session_id = Some("coord".to_string());
    let (mut stranger, _rx2) = swarm_member("stranger", "agent", true);
    stranger.status = "stopped".to_string();
    stranger.detail = Some(note.to_string());
    stranger.report_back_to_session_id = Some("someone-else".to_string());
    let (mut tui_client, _rx3) = swarm_member("tui", "agent", false);
    tui_client.status = "stopped".to_string();
    tui_client.detail = Some("client not attached after server restart".to_string());
    tui_client.report_back_to_session_id = Some("coord".to_string());
    let swarm_state = crate::server::SwarmState::new(
        HashMap::from([
            ("coord".to_string(), coord),
            ("butterfly".to_string(), butterfly),
            ("stranger".to_string(), stranger),
            ("tui".to_string(), tui_client),
        ]),
        HashMap::from([(
            "swarm-1".to_string(),
            HashSet::from([
                "coord".to_string(),
                "butterfly".to_string(),
                "stranger".to_string(),
                "tui".to_string(),
            ]),
        )]),
        HashMap::new(),
        HashMap::from([("swarm-1".to_string(), "coord".to_string())]),
    );

    let sessions = Arc::new(crate::server::session_manager::SessionManager::from_agents(
        HashMap::new(),
    ));
    let queue: jcode_agent_runtime::SoftInterruptQueue = Default::default();
    let queues = Arc::new(RwLock::new(HashMap::from([(
        "coord".to_string(),
        queue.clone(),
    )])));
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(
            "coord",
            &swarm_state,
            &sessions,
            &queues
        )
        .await,
        1
    );
    {
        let pending = queue.lock().unwrap();
        assert_eq!(pending.len(), 1);
        assert!(pending[0].content.contains("butterfly"));
        assert!(!pending[0].content.contains("stranger"));
        assert_eq!(
            pending[0].source,
            jcode_agent_runtime::SoftInterruptSource::System
        );
    }
    let notices: Vec<String> = std::iter::from_fn(|| coord_rx.try_recv().ok())
        .filter_map(|event| match event {
            ServerEvent::Notification { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("butterfly"), "{}", notices[0]);
    assert!(!notices[0].contains("stranger"), "{}", notices[0]);

    // Delivered once: a later reattach does not repeat it.
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(
            "coord",
            &swarm_state,
            &sessions,
            &queues
        )
        .await,
        0
    );
    let members = swarm_state.members.read().await;
    assert_eq!(members.get("butterfly").unwrap().status, "stopped");
    assert!(
        members
            .get("stranger")
            .and_then(|m| m.detail.as_deref())
            .is_some_and(|d| !d.contains("owner notified"))
    );
}

#[tokio::test]
async fn unrestored_notice_retries_model_delivery_despite_available_ui() {
    let owner_id = "unrestored-notice-retry-owner";
    let (state, mut ui_rx) = unrestored_notice_state(owner_id);
    let sessions = Default::default();
    let queues = Default::default();
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues)
            .await,
        0
    );
    assert!(ui_rx.try_recv().is_err());
    assert!(super::super::member_awaits_unrestored_notice(
        &state.members.read().await["recovery-worker"]
    ));

    // Reconnect registers the model queue. The earlier failed delivery
    // must not have consumed the durable recovery marker.
    let queue: jcode_agent_runtime::SoftInterruptQueue = Default::default();
    queues
        .write()
        .await
        .insert(owner_id.to_string(), queue.clone());
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues)
            .await,
        1
    );
    assert_eq!(queue.lock().unwrap().len(), 1);
}

fn unrestored_notice_state(
    owner_id: &str,
) -> (
    crate::server::SwarmState,
    tokio::sync::mpsc::UnboundedReceiver<ServerEvent>,
) {
    let swarm_id = format!("swarm-{owner_id}");
    let (mut owner, owner_rx) = swarm_member(owner_id, "coordinator", false);
    owner.swarm_id = Some(swarm_id.clone());
    let (mut worker, _worker_rx) = swarm_member("recovery-worker", "agent", true);
    worker.swarm_id = Some(swarm_id.clone());
    worker.status = "stopped".to_string();
    worker.detail =
        Some(crate::server::swarm_persistence::IDLE_WORKER_NOT_RESTORED_NOTE.to_string());
    // Exercise the coordinator fallback when no explicit report-back
    // owner survived in a legacy snapshot.
    worker.report_back_to_session_id = None;
    (
        crate::server::SwarmState::new(
            HashMap::from([
                (owner_id.to_string(), owner),
                ("recovery-worker".to_string(), worker),
            ]),
            HashMap::from([(
                swarm_id.clone(),
                HashSet::from([owner_id.to_string(), "recovery-worker".to_string()]),
            )]),
            HashMap::new(),
            HashMap::from([(swarm_id, owner_id.to_string())]),
        ),
        owner_rx,
    )
}

#[tokio::test]
async fn unrestored_notice_concurrent_reconnects_queue_once_without_ui() {
    let owner_id = "unrestored-notice-concurrent-owner";
    let (state, ui_rx) = unrestored_notice_state(owner_id);
    drop(ui_rx);
    let sessions = Default::default();
    let queue: jcode_agent_runtime::SoftInterruptQueue = Default::default();
    let queues = Arc::new(RwLock::new(HashMap::from([(
        owner_id.to_string(),
        queue.clone(),
    )])));
    let (first, second) = tokio::join!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues),
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues),
    );
    assert_eq!(first + second, 1);
    assert_eq!(queue.lock().unwrap().len(), 1);
    assert!(!super::super::member_awaits_unrestored_notice(
        &state.members.read().await["recovery-worker"]
    ));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn unrestored_notice_ignores_worker_with_pending_recovery_intent() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let owner_id = "unrestored-notice-pending-owner";
    let (state, mut ui_rx) = unrestored_notice_state(owner_id);
    let worker_id = "pending-recovery-worker";
    {
        let mut members = state.members.write().await;
        let mut worker = members.remove("recovery-worker").unwrap();
        worker.session_id = worker_id.to_string();
        members.insert(worker_id.to_string(), worker);
    }
    let sessions = Default::default();
    let queue: jcode_agent_runtime::SoftInterruptQueue = Default::default();
    let queues = Arc::new(RwLock::new(HashMap::from([(
        owner_id.to_string(),
        queue.clone(),
    )])));
    crate::server::reload_recovery::persist_intent(
        "reload-notice-pending",
        worker_id,
        crate::server::reload_recovery::ReloadRecoveryRole::Headless,
        crate::tool::selfdev::ReloadRecoveryDirective {
            reconnect_notice: None,
            continuation_message: "Continue interrupted work".to_string(),
            ..Default::default()
        },
        "work in flight before shutdown",
    )
    .unwrap();
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues)
            .await,
        0
    );
    assert!(queue.lock().unwrap().is_empty());
    assert!(ui_rx.try_recv().is_err());
    let members = state.members.read().await;
    assert_eq!(
        members[worker_id].detail.as_deref(),
        Some(crate::server::swarm_persistence::IDLE_WORKER_NOT_RESTORED_NOTE)
    );
    assert!(crate::server::reload_recovery::has_pending_for_session(
        worker_id
    ));
    if let Some(home) = previous_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn unrestored_notice_persists_for_owner_without_live_agent() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let owner_id = "unrestored-notice-durable-owner";
    crate::session::Session::create_with_id(owner_id.to_string(), None, None)
        .save_prepared()
        .unwrap();
    let (state, ui_rx) = unrestored_notice_state(owner_id);
    drop(ui_rx);
    let sessions = Default::default();
    let queues = Default::default();
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues)
            .await,
        1
    );
    let pending = crate::soft_interrupt_store::load(owner_id).unwrap();
    assert_eq!(pending.len(), 1);
    assert!(pending[0].content.contains("recovery-worker"));
    assert_eq!(
        pending[0].source,
        jcode_agent_runtime::SoftInterruptSource::System
    );
    // Rebuild the worker from the persisted swarm snapshot as a second
    // restart would. A reconnect must not append another deferred notice.
    let snapshot =
        crate::server::swarm_persistence::read_transfer_snapshot(&format!("swarm-{owner_id}"))
            .unwrap()
            .unwrap();
    let worker = snapshot
        .members
        .into_iter()
        .find(|member| member.record.session_id == "recovery-worker")
        .unwrap();
    let recovered = crate::server::swarm_persistence::from_persisted_member(
        worker,
        snapshot.updated_at_unix_ms,
        snapshot.updated_at_unix_ms,
        Duration::from_secs(3600),
    )
    .unwrap();
    assert!(!super::super::member_awaits_unrestored_notice(&recovered));
    state
        .members
        .write()
        .await
        .insert("recovery-worker".to_string(), recovered);
    assert_eq!(
        super::super::notify_owner_of_unrestored_idle_workers(owner_id, &state, &sessions, &queues)
            .await,
        0
    );
    assert_eq!(
        crate::soft_interrupt_store::load(owner_id).unwrap().len(),
        1
    );
    if let Some(home) = previous_home {
        crate::env::set_var("JCODE_HOME", home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[path = "swarm_owner_tests/salvage.rs"]
mod salvage;
#[path = "swarm_owner_tests/status.rs"]
mod status;
