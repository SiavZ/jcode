// Purpose: Check legacy imports, interrupted migration, retired fields and per-swarm operation ordering.
// Invariants: Never overwrite a newer durable snapshot or serialize unrelated swarms behind one lock.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_persistence_tests/migration.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-plan/src/model.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn remove_swarm_state_deletes_persisted_snapshot() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let plans = HashMap::from([(
        "swarm-beta".to_string(),
        VersionedPlan {
            items: Vec::new(),
            version: 1,
            participants: Default::default(),
            task_progress: HashMap::new(),
        },
    )]);
    persist_swarm_state("swarm-beta", plans.get("swarm-beta"), None, &[]);
    assert!(state_path("swarm-beta").exists());

    remove_swarm_state("swarm-beta");
    assert!(!state_path("swarm-beta").exists());
}

#[test]
fn load_migrates_legacy_runtime_dir_state() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let legacy = serde_json::json!({
        "swarm_id": "swarm-migrate",
        "coordinator_session_id": "coord-legacy",
        "updated_at_unix_ms": 1u64
    });
    std::fs::create_dir_all(legacy_state_dir()).expect("legacy state dir");
    std::fs::write(
        legacy_state_dir().join("swarm-migrate.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .expect("write legacy snapshot");

    let loaded = load_runtime_state();
    assert_eq!(
        loaded.coordinators.get("swarm-migrate"),
        Some(&"coord-legacy".to_string())
    );
    // Migrated copy lives in the durable dir now.
    let primary = state_path("swarm-migrate");
    assert!(primary.exists());
    remove_swarm_state("swarm-migrate");
    assert!(!primary.exists());
    assert!(load_runtime_state().coordinators.is_empty());
    assert!(!primary.exists(), "legacy state was reimported");
    std::fs::write(primary.with_extension("tmp.42.123"), legacy.to_string()).unwrap();
    assert!(load_runtime_state().coordinators.is_empty());
}

#[test]
fn interrupted_migration_finishes_pending_files_without_replaying_published_ones() {
    let dir = tempfile::TempDir::new().unwrap();
    let _env = test_env(&dir);
    let pending = state_dir().join(".legacy-import");
    std::fs::create_dir_all(&pending).unwrap();
    for swarm in ["existing", "remaining"] {
        let snapshot = serde_json::json!({
            "swarm_id": swarm,
            "coordinator_session_id": "original",
            "updated_at_unix_ms": 1u64
        });
        std::fs::write(pending.join(format!("{swarm}.json")), snapshot.to_string()).unwrap();
    }
    persist_swarm_state("existing", None, Some("updated"), &[]);
    let loaded = load_runtime_state();
    assert_eq!(loaded.coordinators["existing"], "updated");
    assert_eq!(loaded.coordinators["remaining"], "original");
    assert!(!pending.exists());
}

#[test]
fn migration_does_not_clobber_existing_durable_state() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    // Durable dir already has state for this swarm.
    persist_swarm_state("swarm-both", None, Some("coord-new"), &[]);

    // Legacy dir has a stale snapshot for the same swarm.
    let legacy = serde_json::json!({
        "swarm_id": "swarm-both",
        "coordinator_session_id": "coord-old",
        "updated_at_unix_ms": 1u64
    });
    std::fs::create_dir_all(legacy_state_dir()).expect("legacy state dir");
    std::fs::write(
        legacy_state_dir().join("swarm-both.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .expect("write legacy snapshot");

    let loaded = load_runtime_state();
    assert_eq!(
        loaded.coordinators.get("swarm-both"),
        Some(&"coord-new".to_string())
    );
    remove_swarm_state("swarm-both");
    assert!(load_runtime_state().coordinators.is_empty());
}

#[test]
fn state_dir_is_durable_not_runtime() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    // With JCODE_RUNTIME_DIR pinned, the state dir stays sandboxed but must
    // not be the legacy runtime-dir location.
    assert_ne!(state_dir(), legacy_state_dir());
    assert!(state_dir().starts_with(dir.path()));
}

#[test]
fn snapshot_with_retired_dag_fields_still_loads() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    // Snapshots written before the task graph was removed still carry `mode`
    // and `node_meta`; they must keep loading.
    //
    // The snapshot must look *recent*, not epoch-old. Dormant-plan pruning
    // (33cd27330) drops a queued-only plan whose `updated_at_unix_ms` is older
    // than the retention window, so a hardcoded timestamp of `1` would be
    // garbage collected before the mode default could be observed. This test is
    // about legacy field defaulting, not retention, so keep it fresh.
    let updated_at_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock after unix epoch")
        .as_millis() as u64;
    let legacy = serde_json::json!({
        "swarm_id": "swarm-legacy",
        "plan": {
            "items": [{
                "content": "old task",
                "status": "queued",
                "priority": "medium",
                "id": "t1"
            }],
            "version": 2,
            "participants": ["session-1"],
            "mode": "deep",
            "node_meta": {"t1": {"kind": "explore"}}
        },
        "updated_at_unix_ms": updated_at_unix_ms
    });
    std::fs::create_dir_all(state_dir()).expect("state dir");
    std::fs::write(
        state_path("swarm-legacy"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .expect("write legacy snapshot");

    let loaded = load_runtime_state();
    let plan = loaded.plans.get("swarm-legacy").expect("legacy plan");
    assert_eq!(plan.version, 2);
}

/// A persist that captured an older plan must not overwrite a newer durable
/// plan when the calls complete out of order.
///
/// This test parks persist A inside `load_runtime` at `members.read()`
/// (after A has already cloned the v5 plan) behind a held `members.write()`
/// gate, then performs mutator B's work while A is parked: bump the
/// in-memory plan to v6 and run B's persist half (`persist_swarm_state` with
/// the v6 runtime, exactly what B's unblocked `persist_swarm_state_for` does
/// on another worker thread, where its uncontended lock reads resolve
/// without suspending). v6 is then durably on disk. Releasing A regresses
/// the durable snapshot back to v5.
///
/// Post-restart impact: `Server::new` seeds `SwarmState` from
/// `load_runtime_state()` and `recover_headless_sessions_on_startup`
/// (server.rs:584-918) drives recovery from that state, so a regressed
/// snapshot silently restores the older plan: work completed between v5 and
/// v6 flips back to queued/running_stale is
/// lost.
///
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn stale_persist_cannot_regress_newer_plan_version() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let _env = test_env(&dir);

    let mut plan = VersionedPlan::new();
    plan.version = 5;
    plan.items = vec![crate::plan::PlanItem {
        content: "task one".to_string(),
        status: "queued".to_string(),
        priority: "medium".to_string(),
        id: "t1".to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
    }];
    let swarm_state = crate::server::SwarmState::new(
        HashMap::new(),
        HashMap::new(),
        HashMap::from([("swarm-race".to_string(), plan)]),
        HashMap::new(),
    );

    // Gate: hold members.write() so persist A parks inside load_runtime at
    // the final members.read(), AFTER it has already cloned the v5 plan
    // under plans.read().
    let gate = swarm_state.members.write().await;

    let a = tokio::spawn({
        let swarm_state = swarm_state.clone();
        async move {
            crate::server::persist_swarm_state_for("swarm-race", &swarm_state).await;
        }
    });
    // Current-thread test runtime: yielding runs A until it parks on the
    // contended members.read().await, past its v5 plan clone.
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }

    // Mutator B: bump the in-memory plan to v6 ...
    let v6_plan = {
        let mut plans = swarm_state.plans.write().await;
        let plan = plans.get_mut("swarm-race").expect("plan");
        plan.version = 6;
        plan.clone()
    };
    // ... and B's persist half runs to completion while A is parked. In
    // production this is B's own persist_swarm_state_for on another worker
    // thread: nothing gates B on A (there is no per-swarm persist lock), so
    // B's load_runtime observes v6 and its synchronous persist_swarm_state
    // lands v6 on disk before A's task is polled again.
    persist_swarm_state("swarm-race", Some(&v6_plan), None, &[]);
    assert_eq!(
        load_runtime_state()
            .plans
            .get("swarm-race")
            .expect("v6 snapshot")
            .version,
        6,
        "v6 must be durably on disk before A resumes"
    );

    // Release A: it resumes with its stale v5 runtime snapshot. The durable
    // version guard must reject that write.
    drop(gate);
    a.await.expect("persist task");

    let primary = storage::read_json::<PersistedSwarmState>(&state_path("swarm-race"))
        .expect("primary snapshot");
    assert_eq!(
        primary.plan.expect("plan").version,
        6,
        "a stale persist must not regress the durable plan version"
    );
}

#[tokio::test]
async fn persistence_operations_serialize_per_swarm_but_not_globally() {
    let alpha = swarm_operation_lock("swarm-lock-alpha");
    let same_alpha = swarm_operation_lock("swarm-lock-alpha");
    let beta = swarm_operation_lock("swarm-lock-beta");
    assert!(
        Arc::ptr_eq(&alpha, &same_alpha),
        "the same swarm must share one operation lock"
    );
    assert!(
        !Arc::ptr_eq(&alpha, &beta),
        "unrelated swarms must not share a global serialization lock"
    );

    let alpha_guard = alpha.lock().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(20), same_alpha.lock())
            .await
            .is_err(),
        "a second operation for the same swarm must wait"
    );
    let _beta_guard = tokio::time::timeout(Duration::from_millis(100), beta.lock())
        .await
        .expect("an unrelated swarm operation was unnecessarily blocked");
    drop(alpha_guard);
}
