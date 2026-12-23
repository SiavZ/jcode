// Purpose: Check that imported workers recover their original hook identity.
// Invariants: Keep the coordinator free of a fabricated worker identity and clear test registrations.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/group_transfer_hook_tests.rs
// ├── crates/jcode-app-core/src/server/group_transfer/destination.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn import_restores_worker_hook_identity() {
    let _home = TestHome::new();
    let agents = agents();
    let state = state();
    let identity = crate::hooks::SwarmIdentity {
        swarm_id: "hook-swarm".into(),
        coordinator_session_id: "hook-leader".into(),
        parent_session_id: "hook-leader".into(),
        label: Some("task".into()),
        agent_type: Some("reviewer".into()),
    };
    let mut group = swarm("hook-swarm", &["hook-leader", "hook-worker"]);
    group.members[1].hook_identity = Some(identity.clone());
    let transfer = bundle(vec![group], &["hook-leader", "hook-worker"]);
    for session in &transfer.sessions {
        save_session(&session.session_id, 1);
        inbound_lease(&session.session_id, 1);
    }
    crate::hooks::forget_swarm_identity("hook-worker");
    import_bundle(&transfer, &agents, &state).await.unwrap();
    assert_eq!(
        crate::hooks::swarm_identity("hook-worker"),
        Some(identity),
        "an imported worker must keep its swarm hook identity"
    );
    assert_eq!(crate::hooks::swarm_identity("hook-leader"), None);
    crate::hooks::forget_swarm_identity("hook-worker");
}
