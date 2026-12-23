// Purpose: Check elapsed time, live wait metadata, report delivery and no-op transitions.
// Invariants: Prefer an explicit owner and never turn gallery activity into a final report.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm/status_broadcast.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn update_member_status_notifies_coordinator_when_headless_worker_returns_ready() {
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".to_string(),
        HashSet::from(["coord".to_string(), "worker".to_string()]),
    )])));

    let (coord, mut coord_rx) = swarm_member("coord", "coordinator", false);
    let (mut worker, _worker_rx) = swarm_member("worker", "agent", true);
    worker.status = "running".to_string();
    worker.detail = Some("doing task".to_string());
    worker.report_back_to_session_id = Some("coord".to_string());
    {
        let mut members = swarm_members.write().await;
        members.insert("coord".to_string(), coord);
        members.insert("worker".to_string(), worker);
    }

    update_member_status(
        "worker",
        "ready",
        None,
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    let events: Vec<_> = std::iter::from_fn(|| coord_rx.try_recv().ok()).collect();
    assert!(events.iter().any(|event| {
        matches!(
            event,
            ServerEvent::Notification {
                notification_type: NotificationType::Message { .. },
                message,
                ..
            } if message.contains("finished their work and is ready for more")
        )
    }));
}

#[tokio::test]
async fn member_elapsed_time_runs_only_while_active_and_freezes_afterward() {
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".to_string(),
        HashSet::from(["worker".to_string()]),
    )])));
    let (mut worker, _worker_rx) = swarm_member("worker", "agent", true);
    worker.runtime.elapsed_secs = Some(12);
    swarm_members
        .write()
        .await
        .insert("worker".to_string(), worker);

    update_member_status(
        "worker",
        "running",
        None,
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(
        swarm_members
            .read()
            .await
            .get("worker")
            .and_then(|member| member.runtime.elapsed_secs),
        None,
        "active members should derive elapsed time from joined_at"
    );

    {
        let mut members = swarm_members.write().await;
        members.get_mut("worker").unwrap().joined_at = Instant::now() - Duration::from_secs(37);
    }
    update_member_status(
        "worker",
        "completed",
        None,
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    let frozen = swarm_members
        .read()
        .await
        .get("worker")
        .and_then(|member| member.runtime.elapsed_secs)
        .expect("terminal member should retain frozen elapsed time");
    assert!((37..=38).contains(&frozen), "frozen={frozen}");
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        swarm_members
            .read()
            .await
            .get("worker")
            .and_then(|member| member.runtime.elapsed_secs),
        Some(frozen)
    );
}

#[tokio::test]
async fn wait_monitor_publishes_entry_age_and_cleanup_without_tool_events() {
    let sid = "wait_monitor_worker";
    let swarm_id = "wait_monitor_swarm";
    let (mut worker, mut rx) = swarm_member(sid, "agent", true);
    worker.swarm_id = Some(swarm_id.into());
    worker.status = "running".into();
    let members = Arc::new(RwLock::new(HashMap::from([(sid.into(), worker)])));
    let swarms = Arc::new(RwLock::new(HashMap::from([(
        swarm_id.into(),
        HashSet::from([sid.into()]),
    )])));
    let monitor = tokio::spawn(monitor_wait_status(members, swarms));
    let guard = crate::wait_registry::register(sid, "Waiting for build");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(ServerEvent::SwarmStatus { members }) = rx.recv().await
                && members.iter().any(|member| {
                    member.runtime.wait_reason.as_deref() == Some("Waiting for build")
                })
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    // Age refreshes are coalesced to a 5s tick.
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(ServerEvent::SwarmStatus { members }) = rx.recv().await
                && members
                    .iter()
                    .any(|member| member.runtime.wait_age_secs.is_some_and(|age| age >= 1))
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    drop(guard);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(ServerEvent::SwarmStatus { members }) = rx.recv().await
                && members.iter().all(|member| {
                    member.runtime.wait_reason.is_none() && member.runtime.wait_age_secs.is_none()
                })
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    monitor.abort();
    let _ = monitor.await;
}

#[tokio::test]
async fn wait_metadata_snapshots_are_live_and_clear_after_completion() {
    let sid = "snapshot_wait_metadata";
    let (mut worker, mut rx) = swarm_member(sid, "agent", true);
    worker.runtime.wait_reason = Some("stale persisted wait".into());
    worker.runtime.wait_age_secs = Some(999);
    let members = Arc::new(RwLock::new(HashMap::from([(sid.to_string(), worker)])));
    let guard = crate::wait_registry::register(sid, "Waiting for background task");
    broadcast_swarm_status_now(vec![sid.into()], &members).await;
    let ServerEvent::SwarmStatus { members: snapshot } = rx.try_recv().unwrap() else {
        panic!("expected swarm status");
    };
    assert_eq!(
        snapshot[0].runtime.wait_reason.as_deref(),
        Some("Waiting for background task")
    );
    assert_eq!(snapshot[0].runtime.wait_age_secs, Some(0));
    drop(guard);
    broadcast_swarm_status_now(vec![sid.into()], &members).await;
    let ServerEvent::SwarmStatus { members: snapshot } = rx.try_recv().unwrap() else {
        panic!("expected swarm status");
    };
    assert_eq!(snapshot[0].runtime.wait_reason, None);
    assert_eq!(snapshot[0].runtime.wait_age_secs, None);
}

#[tokio::test]
async fn update_member_status_prefers_explicit_report_back_owner_over_coordinator() {
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".to_string(),
        HashSet::from([
            "coord".to_string(),
            "owner".to_string(),
            "worker".to_string(),
        ]),
    )])));

    let (coord, mut coord_rx) = swarm_member("coord", "coordinator", false);
    let (owner, mut owner_rx) = swarm_member("owner", "agent", false);
    let (mut worker, _worker_rx) = swarm_member("worker", "agent", true);
    worker.status = "running".to_string();
    worker.detail = Some("doing task".to_string());
    worker.report_back_to_session_id = Some("owner".to_string());
    {
        let mut members = swarm_members.write().await;
        members.insert("coord".to_string(), coord);
        members.insert("owner".to_string(), owner);
        members.insert("worker".to_string(), worker);
    }

    update_member_status(
        "worker",
        "ready",
        None,
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    let owner_events: Vec<_> = std::iter::from_fn(|| owner_rx.try_recv().ok()).collect();
    assert!(owner_events.iter().any(|event| {
        matches!(
            event,
            ServerEvent::Notification {
                notification_type: NotificationType::Message { .. },
                message,
                ..
            } if message.contains("finished their work and is ready for more")
        )
    }));
    let coord_events: Vec<_> = std::iter::from_fn(|| coord_rx.try_recv().ok()).collect();
    assert!(coord_events.iter().all(|event| {
        !matches!(
            event,
            ServerEvent::Notification {
                notification_type: NotificationType::Message { .. },
                message,
                ..
            } if message.contains("finished their work and is ready for more")
        )
    }));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn update_member_status_includes_completion_report_in_owner_notification() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    let tasks = vec![
        crate::todo::TodoItem {
            id: "offline".into(),
            content: "Offline checks".into(),
            status: "completed".into(),
            stage: Some(1),
            group: Some("security".into()),
            ..Default::default()
        },
        crate::todo::TodoItem {
            id: "live".into(),
            content: "Live acceptance".into(),
            status: "pending".into(),
            stage: Some(1),
            group: Some("security".into()),
            ..Default::default()
        },
    ];
    crate::todo::save_todos("worker", &tasks).unwrap();
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".to_string(),
        HashSet::from(["coord".to_string(), "worker".to_string()]),
    )])));

    let (coord, mut coord_rx) = swarm_member("coord", "coordinator", false);
    let (mut worker, _worker_rx) = swarm_member("worker", "agent", true);
    worker.status = "running".to_string();
    worker.report_back_to_session_id = Some("coord".to_string());
    {
        let mut members = swarm_members.write().await;
        members.insert("coord".to_string(), coord);
        members.insert("worker".to_string(), worker);
    }

    update_member_status_with_report(
        "worker",
        "ready",
        None,
        Some("Validated the parser and all tests passed.".to_string()),
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    let events: Vec<_> = std::iter::from_fn(|| coord_rx.try_recv().ok()).collect();
    if let Some(previous) = previous_home {
        crate::env::set_var("JCODE_HOME", previous);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    assert!(events.iter().any(|event| {
        matches!(
            event,
            ServerEvent::Notification {
                notification_type: NotificationType::Message { .. },
                message,
                ..
            } if message.contains("Final response:\nValidated the parser")
                && message.contains("Phase 1 · security: 1/2 completed")
                && message.contains("- [pending] Live acceptance")
        )
    }));
}

#[tokio::test]
async fn forced_stop_does_not_promote_gallery_activity_to_final_response() {
    for status in ["stopped", "failed", "crashed"] {
        let members = Arc::new(RwLock::new(HashMap::new()));
        let swarms = Arc::new(RwLock::new(HashMap::from([(
            "swarm-1".to_string(),
            HashSet::from(["coord".to_string(), "worker".to_string()]),
        )])));
        let (coord, mut events) = swarm_member("coord", "coordinator", false);
        let (mut worker, _rx) = swarm_member("worker", "agent", true);
        worker.status = "running".into();
        worker.report_back_to_session_id = Some("coord".into());
        worker.output_tail = Some("Applied fix, running validation".into());
        worker.latest_completion_report = Some("stale previous turn".into());
        members
            .write()
            .await
            .extend([("coord".into(), coord), ("worker".into(), worker)]);
        for _ in 0..2 {
            update_member_status("worker", status, None, &members, &swarms, None, None, None).await;
        }
        let members = members.read().await;
        assert_eq!(members["worker"].latest_completion_report.as_deref(), None);
        assert!(members["worker"].output_tail.is_none());
        let notifications: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                ServerEvent::Notification { message, .. } => Some(message),
                _ => None,
            })
            .collect();
        assert_eq!(notifications.len(), 1, "{status}: {notifications:?}");
        assert!(notifications[0].contains("No report captured."));
        assert!(!notifications[0].contains("Applied fix, running validation"));
        assert!(!notifications[0].contains("stale previous turn"));
    }
}

#[tokio::test]
async fn update_member_status_skips_noop_broadcasts() {
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::from([(
        "swarm-1".to_string(),
        HashSet::from(["worker".to_string()]),
    )])));

    let (worker, mut worker_rx) = swarm_member("worker", "agent", false);
    swarm_members
        .write()
        .await
        .insert("worker".to_string(), worker);

    update_member_status(
        "worker",
        "ready",
        None,
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    assert!(worker_rx.try_recv().is_err());

    update_member_status(
        "worker",
        "busy",
        Some("working".to_string()),
        &swarm_members,
        &swarms_by_id,
        None,
        None,
        None,
    )
    .await;

    assert!(matches!(
        worker_rx.try_recv(),
        Ok(ServerEvent::SwarmStatus { members }) if members.len() == 1
            && members[0].session_id == "worker"
            && members[0].status == "busy"
            && members[0].detail.as_deref() == Some("working")
    ));
}
