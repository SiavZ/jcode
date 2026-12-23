// Purpose: Check compaction totals, live spawned counts and the connected-session lock order.
// Invariants: Bound retained rankings and prove a blocked registry read leaves the connection map writable.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state_tests.rs
// ├── crates/jcode-app-core/src/server/debug_server_compaction.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Server session population and compaction accounting regression tests.
use super::*;
use std::time::Duration;

#[test]
fn compaction_memory_totals_keep_lengths_separate_from_unique_capacities() {
    let mut totals = CompactionMemoryTotals::default();
    totals.observe(
        "canonical",
        &serde_json::json!({"compaction": {
            "summary_text_bytes": 10, "encrypted_content_bytes": 20,
            "retained_payload_capacity_bytes": 64,
            "persisted_metadata_payload_capacity_bytes": 0
        }}),
    );
    totals.observe(
        "metadata",
        &serde_json::json!({"compaction": {
            "summary_text_bytes": 3, "encrypted_content_bytes": 4,
            "retained_payload_capacity_bytes": 16,
            "persisted_metadata_payload_capacity_bytes": 128
        }}),
    );
    let result = totals.into_json();
    assert_eq!(result["summary_text_bytes"], 13);
    assert_eq!(result["encrypted_content_bytes"], 24);
    assert_eq!(result["retained_payload_capacity_bytes"], 80);
    assert_eq!(result["persisted_metadata_payload_capacity_bytes"], 128);
    assert_eq!(result["total_retained_payload_capacity_bytes"], 208);
    assert_eq!(
        result["top_by_retained_payload_capacity_bytes"][0]["session_id"],
        "metadata"
    );
}

#[test]
fn compaction_memory_totals_missing_fields_are_zero_and_top_is_bounded() {
    let mut totals = CompactionMemoryTotals::default();
    totals.observe("missing", &serde_json::json!({}));
    totals.observe(
        "old",
        &serde_json::json!({"compaction": {
            "summary_text_bytes": 5, "encrypted_content_bytes": 7
        }}),
    );
    for i in 1..=15u64 {
        totals.observe(
            &format!("session-{i}"),
            &serde_json::json!({"compaction": {
                "retained_payload_capacity_bytes": i
            }}),
        );
    }
    let result = totals.into_json();
    assert_eq!(result["summary_text_bytes"], 5);
    assert_eq!(result["encrypted_content_bytes"], 7);
    assert_eq!(result["total_retained_payload_capacity_bytes"], 120);
    assert_eq!(result["persisted_metadata_payload_capacity_bytes"], 0);
    let top = result["top_by_retained_payload_capacity_bytes"]
        .as_array()
        .unwrap();
    assert_eq!(top.len(), 12);
    assert_eq!(top[0]["retained_payload_capacity_bytes"], 15);
    assert_eq!(top[11]["retained_payload_capacity_bytes"], 4);
}

#[tokio::test]
async fn connected_session_snapshot_releases_connections_before_waiting_for_sessions() {
    let sessions = Arc::new(crate::server::session_manager::SessionManager::new());
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));

    let sessions_gate = sessions.write_for_test().await;
    let snapshot = connected_session_snapshot(&sessions, &client_connections, &swarm_members);
    tokio::pin!(snapshot);
    tokio::select! {
        _ = &mut snapshot => panic!("snapshot unexpectedly completed"),
        _ = tokio::time::sleep(Duration::from_millis(20)) => {}
    }

    let connections_guard =
        tokio::time::timeout(Duration::from_millis(100), client_connections.write())
            .await
            .expect("debug snapshot retained connections while waiting for sessions");
    drop(connections_guard);

    drop(sessions_gate);
    let (connected_agents, members) = tokio::time::timeout(Duration::from_secs(1), &mut snapshot)
        .await
        .expect("debug snapshot deadlocked");
    assert!(connected_agents.is_empty());
    assert!(members.is_empty());
}

#[test]
fn spawned_swarm_agent_count_only_includes_live_owned_sessions() {
    let live_session_ids = HashSet::from([
        "root".to_string(),
        "worker-running".to_string(),
        "worker-ready".to_string(),
    ]);
    let spawned_session_ids = [
        "worker-running".to_string(),
        "worker-ready".to_string(),
        "worker-stale".to_string(),
    ];

    assert_eq!(
        count_live_spawned_swarm_agents(&live_session_ids, spawned_session_ids.iter()),
        2
    );
}
