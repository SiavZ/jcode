// Purpose: Round-trip swarm state and check stale running workers, detached clients and retention deadlines.
// Invariants: Preserve recent reports and distinguish recovery-induced terminal timestamps from legacy snapshot ages.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_hook_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/backups.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_hook_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests/backups.rs
// └── crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
use super::*;
use std::time::{Duration, Instant};

struct EnvGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    runtime: Option<std::ffi::OsString>,
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        if let Some(value) = self.runtime.take() {
            crate::env::set_var("JCODE_RUNTIME_DIR", value);
        } else {
            crate::env::remove_var("JCODE_RUNTIME_DIR");
        }
    }
}

fn test_env(dir: &tempfile::TempDir) -> EnvGuard {
    let lock = storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", dir.path());
    EnvGuard {
        _lock: lock,
        runtime: previous,
    }
}

#[test]
fn persisted_swarm_state_round_trips_and_marks_running_stale() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let mut plans = HashMap::new();
    plans.insert(
        "swarm-alpha".to_string(),
        VersionedPlan {
            items: vec![crate::plan::PlanItem {
                content: "do thing".to_string(),
                status: "running".to_string(),
                priority: "high".to_string(),
                id: "task-1".to_string(),
                subsystem: None,
                file_scope: Vec::new(),
                blocked_by: Vec::new(),
                assigned_to: Some("session-1".to_string()),
            }],
            version: 3,
            participants: ["session-1".to_string(), "session-2".to_string()]
                .into_iter()
                .collect(),
            task_progress: HashMap::from([(
                "task-1".to_string(),
                SwarmTaskProgress {
                    assigned_session_id: Some("session-1".to_string()),
                    assignment_summary: Some("do thing".to_string()),
                    assigned_at_unix_ms: Some(10),
                    started_at_unix_ms: Some(20),
                    last_heartbeat_unix_ms: Some(30),
                    last_detail: Some("tool start: read".to_string()),
                    last_checkpoint_unix_ms: Some(40),
                    checkpoint_summary: Some("tool done: read".to_string()),
                    completed_at_unix_ms: None,
                    stale_since_unix_ms: None,
                    heartbeat_count: Some(2),
                    checkpoint_count: Some(1),
                    dead_assignee_reclaims: None,
                },
            )]),
        },
    );
    let coordinators = HashMap::from([("swarm-alpha".to_string(), "session-2".to_string())]);
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let members = vec![SwarmMember {
        session_id: "session-1".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: Some(PathBuf::from("/tmp/swarm-alpha")),
        swarm_id: Some("swarm-alpha".to_string()),
        swarm_enabled: true,
        status: "running".to_string(),
        detail: Some("writing tests".to_string()),
        friendly_name: Some("fox".to_string()),
        report_back_to_session_id: Some("session-2".to_string()),
        latest_completion_report: None,
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }];

    persist_swarm_state(
        "swarm-alpha",
        plans.get("swarm-alpha"),
        coordinators.get("swarm-alpha").map(String::as_str),
        &members,
    );
    let loaded = load_runtime_state();

    let loaded_plan = loaded.plans.get("swarm-alpha").expect("loaded plan");
    assert_eq!(loaded_plan.version, 3);
    assert_eq!(loaded_plan.items.len(), 1);
    assert_eq!(loaded_plan.items[0].status, "running_stale");
    let progress = loaded_plan
        .task_progress
        .get("task-1")
        .expect("task progress");
    assert_eq!(progress.assigned_session_id.as_deref(), Some("session-1"));
    assert_eq!(
        progress.checkpoint_summary.as_deref(),
        Some("tool done: read")
    );
    assert!(progress.stale_since_unix_ms.is_some());
    assert_eq!(
        loaded.coordinators.get("swarm-alpha"),
        Some(&"session-2".to_string())
    );
    let recovered_member = loaded.members.get("session-1").expect("recovered member");
    assert_eq!(recovered_member.role, "agent");
    assert_eq!(
        recovered_member.report_back_to_session_id.as_deref(),
        Some("session-2")
    );
    assert_eq!(recovered_member.status, "crashed");
    assert_eq!(
        recovered_member.detail.as_deref(),
        Some("writing tests (recovered after reload while running)")
    );
    assert_eq!(
        loaded.swarms_by_id.get("swarm-alpha"),
        Some(&HashSet::from(["session-1".to_string()]))
    );
}

#[test]
fn ready_headless_member_with_report_stops_without_losing_report() {
    // A headless worker that finished its task has no process after restart.
    // Preserve its report, but do not eagerly reconstruct the full Agent just
    // to keep an idle worker reusable indefinitely.
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let members = vec![SwarmMember {
        session_id: "session-ready".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: Some(PathBuf::from("/tmp/swarm-gamma")),
        swarm_id: Some("swarm-gamma".to_string()),
        swarm_enabled: true,
        status: "ready".to_string(),
        detail: None,
        friendly_name: Some("pig".to_string()),
        report_back_to_session_id: Some("session-coordinator".to_string()),
        latest_completion_report: Some("Done. Built the worker; all tests pass.".to_string()),
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }];

    persist_swarm_state("swarm-gamma", None, None, &members);
    let loaded = load_runtime_state();

    let recovered = loaded.members.get("session-ready").expect("member");
    assert_eq!(recovered.status, "stopped");
    assert_eq!(
        recovered.detail.as_deref(),
        Some("idle worker not restored after server restart")
    );
    assert_eq!(
        recovered.latest_completion_report.as_deref(),
        Some("Done. Built the worker; all tests pass.")
    );
}

#[test]
fn ready_detached_client_stops_on_reload_until_it_reattaches() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let members = vec![SwarmMember {
        session_id: "session-detached".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: Some(PathBuf::from("/tmp/swarm-client")),
        swarm_id: Some("swarm-client".to_string()),
        swarm_enabled: true,
        status: "ready".to_string(),
        detail: None,
        friendly_name: Some("finch".to_string()),
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }];

    persist_swarm_state("swarm-client", None, None, &members);
    let loaded = load_runtime_state();
    let recovered = loaded.members.get("session-detached").expect("member");
    assert_eq!(recovered.status, "stopped");
    assert_eq!(
        recovered.detail.as_deref(),
        Some("client not attached after server restart")
    );
}

#[test]
fn dormant_plan_expiry_preserves_active_work_and_prunes_old_unassigned_graphs() {
    let item = |status: &str, assigned_to: Option<&str>| crate::plan::PlanItem {
        content: "task".to_string(),
        status: status.to_string(),
        priority: "medium".to_string(),
        id: format!("{status}-{}", assigned_to.unwrap_or("none")),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: assigned_to.map(str::to_string),
    };
    let plan = |items| PersistedVersionedPlan {
        items,
        version: 1,
        participants: Vec::new(),
        task_progress: HashMap::new(),
    };
    let now = 10_000_000u64;
    let retention = Duration::from_secs(60);
    let old = now - retention.as_millis() as u64;

    assert!(persisted_plan_is_expired(
        &plan(Vec::new()),
        now,
        now,
        retention
    ));
    assert!(persisted_plan_is_expired(
        &plan(vec![item("queued", None), item("completed", None)]),
        old,
        now,
        retention
    ));
    assert!(!persisted_plan_is_expired(
        &plan(vec![item("running", Some("worker"))]),
        old,
        now,
        retention
    ));
    assert!(!persisted_plan_is_expired(
        &plan(vec![item("queued", None)]),
        now,
        now,
        retention
    ));
}

#[test]
fn terminal_member_retention_preserves_recent_reports_and_prunes_expired_records() {
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: "session-terminal".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: Some(PathBuf::from("/tmp/swarm-terminal")),
        swarm_id: Some("swarm-terminal".to_string()),
        swarm_enabled: true,
        status: "completed".to_string(),
        detail: Some("done".to_string()),
        friendly_name: Some("otter".to_string()),
        report_back_to_session_id: Some("session-coordinator".to_string()),
        latest_completion_report: Some("All targeted tests passed.".to_string()),
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: Some("retention test".to_string()),
    };
    let loaded_at = 10_000_000;
    let mut persisted = to_persisted_member(&member, loaded_at);
    persisted.terminal_since_unix_ms = Some(loaded_at - 30_000);

    let recent = from_persisted_member(
        persisted.clone(),
        loaded_at,
        loaded_at,
        Duration::from_secs(60),
    )
    .expect("recent terminal member remains inspectable");
    assert_eq!(
        recent.latest_completion_report.as_deref(),
        Some("All targeted tests passed.")
    );
    assert!(recent.last_status_change.elapsed() >= Duration::from_secs(30));

    assert!(
        from_persisted_member(persisted, loaded_at, loaded_at, Duration::from_secs(10),).is_none(),
        "expired terminal member should be pruned"
    );
}

#[test]
fn legacy_terminal_member_uses_snapshot_time_as_retention_fallback() {
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: "session-legacy-terminal".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some("swarm-legacy".to_string()),
        swarm_enabled: true,
        status: "failed".to_string(),
        detail: Some("old failure".to_string()),
        friendly_name: Some("badger".to_string()),
        report_back_to_session_id: None,
        latest_completion_report: Some("legacy report".to_string()),
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    };
    let loaded_at = 20_000_000;
    let mut persisted = to_persisted_member(&member, loaded_at);
    persisted.terminal_since_unix_ms = None;

    assert!(
        from_persisted_member(
            persisted,
            loaded_at - 20_000,
            loaded_at,
            Duration::from_secs(10),
        )
        .is_none(),
        "legacy records should age from their containing snapshot"
    );
}

#[test]
fn recovery_induced_terminal_status_starts_retention_at_load_time() {
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: "session-ready-recovery".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some("swarm-recovery".to_string()),
        swarm_enabled: true,
        status: "ready".to_string(),
        detail: None,
        friendly_name: Some("hare".to_string()),
        report_back_to_session_id: None,
        latest_completion_report: Some("finished just before restart".to_string()),
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    };
    let loaded_at = 300_000_000;
    let mut persisted = to_persisted_member(&member, loaded_at);
    persisted.terminal_since_unix_ms = None;

    let recovered = from_persisted_member(
        persisted,
        loaded_at - Duration::from_secs(48 * 60 * 60).as_millis() as u64,
        loaded_at,
        Duration::from_secs(24 * 60 * 60),
    )
    .expect("recovery-induced terminal status should receive a fresh retention window");
    assert_eq!(recovered.status, "stopped");
    assert!(recovered.last_status_change.elapsed() < Duration::from_secs(1));
}

#[test]
fn startup_gc_removes_expired_terminal_members_from_durable_snapshot() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let members = vec![SwarmMember {
        session_id: "session-expired".to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some("swarm-expired".to_string()),
        swarm_enabled: true,
        status: "completed".to_string(),
        detail: None,
        friendly_name: Some("fox".to_string()),
        report_back_to_session_id: None,
        latest_completion_report: Some("report retained until expiry".to_string()),
        role: "agent".to_string(),
        joined_at: Instant::now(),
        last_status_change: Instant::now(),
        is_headless: true,
        output_tail: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
        task_label: None,
    }];
    persist_swarm_state("swarm-expired", None, None, &members);

    let path = state_path("swarm-expired");
    let mut persisted = storage::read_json::<PersistedSwarmState>(&path).expect("snapshot");
    persisted.members[0].terminal_since_unix_ms =
        Some(now_unix_ms().saturating_sub(Duration::from_secs(48 * 60 * 60).as_millis() as u64));
    storage::write_json_fast(&path, &persisted).expect("age terminal member");

    let loaded = load_runtime_state();
    assert!(!loaded.members.contains_key("session-expired"));
    assert!(
        !path.exists(),
        "empty snapshot should be deleted after startup collection"
    );
}

#[path = "swarm_persistence_hook_tests.rs"]
mod hook_identity;

#[path = "swarm_persistence_tests/backups.rs"]
mod backups;
#[path = "swarm_persistence_tests/migration.rs"]
mod migration;
