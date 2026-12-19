// Purpose: Exercise installation, revocation, lease binding and status filtering with dummy connections.
// Invariants: An expired grant must clear once idle and neither paths outside scope nor private output fields may pass.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/cloud_environment/tests.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[test]
fn installation_waits_for_idle_loaded_history() {
    assert!(!installation_ready(true, false));
    assert!(!installation_ready(true, true));
    assert!(!installation_ready(false, false));
    assert!(installation_ready(false, true));
}

#[test]
fn revoked_expiry_retries_clear_once_when_idle() {
    use tokio::io::AsyncBufReadExt;
    let mut app = super::super::tests::create_test_app();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let mut remote = RemoteConnection::dummy();
        let peer = remote.take_dummy_peer().unwrap();
        let (reader, _writer) = peer.into_split();
        let mut reader = tokio::io::BufReader::new(reader);
        app.remote_session_id = Some("expired-bridge-test".into());
        app.is_processing = true;
        app.cloud_environment.grant = Some(Grant {
            session: "expired-bridge-test".into(),
            deadline: tokio::time::Instant::now(),
            // The timer already revoked access during an active turn.
            // Its false live flag must not suppress later idle cleanup.
            live: Arc::new(AtomicBool::new(false)),
            tasks: vec![],
            clear_after_idle: true,
        });
        assert!(!app.cloud_environment_idle_clear_due());
        app.prepare_cloud_environment(&mut remote).await.unwrap();
        let mut line = String::new();
        assert!(
            tokio::time::timeout(Duration::from_millis(10), reader.read_line(&mut line))
                .await
                .is_err()
        );
        assert!(
            app.cloud_environment
                .grant
                .as_ref()
                .unwrap()
                .clear_after_idle
        );

        app.is_processing = false;
        assert!(app.cloud_environment_idle_clear_due());
        app.prepare_cloud_environment(&mut remote).await.unwrap();
        reader.read_line(&mut line).await.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["type"], "configure_tools");
        assert_eq!(request["tools"]["custom"], json!([]));
        assert!(!app.cloud_environment_idle_clear_due());
        assert!(
            !app.cloud_environment
                .grant
                .as_ref()
                .unwrap()
                .clear_after_idle
        );
        for _ in 0..3 {
            app.prepare_cloud_environment(&mut remote).await.unwrap();
        }
        line.clear();
        assert!(
            tokio::time::timeout(Duration::from_millis(10), reader.read_line(&mut line))
                .await
                .is_err()
        );
    });
}
#[test]
fn callback_grant_is_bound_to_active_session_and_expiry() {
    let live = Arc::new(AtomicBool::new(true));
    let mut grant = Grant {
        session: "expected".into(),
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
        live: live.clone(),
        tasks: vec![],
        clear_after_idle: true,
    };
    assert!(grant.allows(Some("expected"), "expected"));
    assert!(!grant.allows(Some("expected"), "other"));
    assert!(!grant.allows(Some("other"), "expected"));
    assert!(!grant.allows(None, "expected"));
    grant.deadline = tokio::time::Instant::now();
    assert!(!grant.allows(Some("expected"), "expected"));
    grant.deadline += Duration::from_secs(30);
    live.store(false, Ordering::SeqCst);
    assert!(!grant.allows(Some("expected"), "expected"));
}
#[test]
fn dropping_grant_revokes_shared_authority() {
    let live = Arc::new(AtomicBool::new(true));
    drop(Grant {
        session: "session".into(),
        deadline: tokio::time::Instant::now() + Duration::from_secs(30),
        live: live.clone(),
        tasks: vec![],
        clear_after_idle: true,
    });
    assert!(!live.load(Ordering::SeqCst));
}
#[test]
fn callback_request_is_closed_and_path_scoped() {
    assert!(valid_request(
        &json!({"action":"fetch","resource":{"kind":"env_var","name":"API_KEY"}})
    ));
    for request in [
        json!({"action":"shell"}),
        json!({"action":"fetch"}),
        json!({"action":"status","value":"secret"}),
        json!({"action":"fetch","resource":{"kind":"project_file","path":"../secret"}}),
        json!({"action":"fetch","resource":{"kind":"credential","name":"ssh"}}),
    ] {
        assert!(
            !valid_request(&request),
            "unexpected accepted request: {request}"
        );
    }
}
#[test]
fn outputs_never_forward_secret_fields() {
    assert!(safe_status(br#"{"ok":true,"code":"available","applied":0,"skipped":1}"#).is_some());
    assert!(
        safe_status(br#"{"ok":true,"code":"available","applied":0,"skipped":1,"value":"secret"}"#)
            .is_none()
    );
    assert!(safe_status(br#"{"ok":true,"code":"secret","applied":0,"skipped":0}"#).is_none());
    assert!(safe_status(br#"{"ok":true,"code":"received","applied":257,"skipped":0}"#).is_none());
    assert!(safe_status(b"not json").is_none());
}
#[test]
fn grant_requires_exact_session_host_root_and_fresh_time() {
    let now = chrono::Utc::now();
    let root = tempfile::tempdir().unwrap();
    let mut lease = crate::storage::SessionLease {
        session_id: "session".into(),
        epoch: 1,
        away_host: Some("host".into()),
        repo_root: Some(root.path().canonicalize().unwrap().to_str().unwrap().into()),
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: now.to_rfc3339(),
    };
    assert!(lease_remaining(&lease, "session", "session", "host", now).is_some());
    assert!(lease_remaining(&lease, "other", "session", "host", now).is_none());
    assert!(lease_remaining(&lease, "session", "session", "other", now).is_none());
    lease.updated_at = (now
        - chrono::Duration::seconds(crate::cloud_environment::local_access_seconds()))
    .to_rfc3339();
    assert!(lease_remaining(&lease, "session", "session", "host", now).is_none());
    lease.updated_at = (now + chrono::Duration::seconds(1)).to_rfc3339();
    assert!(lease_remaining(&lease, "session", "session", "host", now).is_none());
}
