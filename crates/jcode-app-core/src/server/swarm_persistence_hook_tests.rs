// Purpose: Round-trip hook identity through serialized member records and legacy JSON.
// Invariants: Restore the captured identity independently of the live registry and accept records without the field.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_persistence_hook_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_tests.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn hook_identity_survives_a_persisted_member_reload() {
    let dir = tempfile::TempDir::new().unwrap();
    let _environment = test_env(&dir);
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let session_id = "session-hook-identity-reload";
    let member = SwarmMember {
        session_id: session_id.to_string(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: Some("swarm-hook-identity".to_string()),
        swarm_enabled: true,
        status: "completed".to_string(),
        detail: None,
        friendly_name: None,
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
    };
    let identity = crate::hooks::SwarmIdentity {
        swarm_id: "swarm-hook-identity".into(),
        coordinator_session_id: "coord".into(),
        parent_session_id: "coord".into(),
        label: Some("task".into()),
        agent_type: Some("reviewer".into()),
    };
    crate::hooks::register_swarm_identity(session_id, identity.clone());
    let persisted = to_persisted_member(&member, now_unix_ms());
    // Simulate a daemon restart: the in-memory registry is empty again.
    crate::hooks::forget_swarm_identity(session_id);
    let json = serde_json::to_string(&persisted).unwrap();
    let reloaded: PersistedSwarmMember = serde_json::from_str(&json).unwrap();
    assert_eq!(reloaded.hook_identity.as_ref(), Some(&identity));
    // Legacy snapshots without the field still load.
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    value.as_object_mut().unwrap().remove("hook_identity");
    let legacy: PersistedSwarmMember = serde_json::from_value(value).unwrap();
    assert!(legacy.hook_identity.is_none());
    write_transfer_snapshot(&PersistedSwarmState {
        swarm_id: "swarm-hook-identity".into(),
        plan: None,
        coordinator_session_id: None,
        members: vec![reloaded],
        updated_at_unix_ms: now_unix_ms(),
    })
    .unwrap();
    let restored = load_runtime_state();
    assert!(restored.members.contains_key(session_id));
    assert_eq!(crate::hooks::swarm_identity(session_id), Some(identity));
    crate::hooks::forget_swarm_identity(session_id);
}
