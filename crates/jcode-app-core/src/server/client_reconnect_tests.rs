// Purpose: Check reattachment and expiry of idle unsaved sessions with and without a swarm entry.
// Invariants: Reuse the same live agent during grace and prevent an older timer from deleting a newer attachment.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_reconnect_tests.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_grace_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn unsaved_idle_session_retains_same_agent_for_reattachment() {
    let _lock = crate::storage::lock_test_env();
    let _home = Home::new();
    let fixture = Fixture::new(false).await;
    let ((), ()) = tokio::join!(fixture.cleanup(false, Duration::from_secs(2)), async {
        fixture.wait_for_detach().await;
        assert!(!crate::session::session_exists(&fixture.id));
        // These locks must remain available during the reconnect grace.
        let _agent = fixture
            .agent
            .try_lock()
            .expect("grace cannot hold agent lock");
        drop(_agent);
        fixture.attach_successor().await;
    });
    assert!(Arc::ptr_eq(
        fixture.sessions.read().await.get(&fixture.id).unwrap(),
        &fixture.agent
    ));
    assert!(fixture.connections.read().await.contains_key("successor"));
    assert!(fixture.members.read().await.contains_key(&fixture.id));
    assert!(!crate::session::session_exists(&fixture.id));
}

#[tokio::test]
async fn unsaved_idle_session_expires_without_persisting_or_leaking() {
    let _lock = crate::storage::lock_test_env();
    let _home = Home::new();
    let fixture = Fixture::new(false).await;
    let grace = Duration::from_millis(60);
    let start = Instant::now();
    timeout(Duration::from_secs(1), fixture.cleanup(false, grace))
        .await
        .unwrap();
    assert!(start.elapsed() >= grace);
    assert!(!fixture.sessions.read().await.contains_key(&fixture.id));
    assert!(!fixture.members.read().await.contains_key(&fixture.id));
    assert!(fixture.connections.read().await.is_empty());
    assert!(!crate::session::session_exists(&fixture.id));
}

#[tokio::test]
async fn unsaved_idle_session_without_swarm_member_still_expires() {
    // A client that disconnects before subscribe registers a swarm member
    // (window closed mid-subscribe) must not be mistaken for a replaced
    // attachment. Previously this leaked the Agent for the server lifetime.
    let _lock = crate::storage::lock_test_env();
    let _home = Home::new();
    let fixture = Fixture::new(false).await;
    fixture.members.write().await.clear();
    timeout(
        Duration::from_secs(1),
        fixture.cleanup(false, Duration::from_millis(60)),
    )
    .await
    .unwrap();
    assert!(!fixture.sessions.read().await.contains_key(&fixture.id));
    assert!(fixture.connections.read().await.is_empty());
}

#[tokio::test]
async fn old_grace_cannot_remove_successor_that_already_detached_again() {
    let _lock = crate::storage::lock_test_env();
    let _home = Home::new();
    let fixture = Fixture::new(false).await;
    tokio::join!(fixture.cleanup(false, Duration::from_millis(100)), async {
        fixture.wait_for_detach().await;
        fixture.attach_successor().await;
        detach_client_attachment(
            &fixture.id,
            "successor",
            "successor-debug",
            &fixture.connections,
            &Arc::new(RwLock::new(ClientDebugState::default())),
            &fixture.members,
        )
        .await;
    });
    assert!(fixture.connections.read().await.is_empty());
    assert!(
        fixture.sessions.read().await.contains_key(&fixture.id),
        "successor owns its own grace/cleanup"
    );
    assert!(fixture.members.read().await.contains_key(&fixture.id));
}
