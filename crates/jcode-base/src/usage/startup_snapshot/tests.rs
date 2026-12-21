// Purpose: Exercise private snapshot reads, generation capture and expired window removal.
// Invariants: Reject unsafe file modes, symlinks, oversized content and superseded publishers.
// Outbound module/file tree:
// crates/jcode-base/src/usage/startup_snapshot/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/usage/startup_snapshot.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::os::unix::{fs::PermissionsExt, net::UnixListener};

#[test]
fn generation_and_age_fail_closed() {
    let socket = Path::new("/example.sock");
    let identity = SocketIdentity {
        device: 1,
        inode: 2,
        changed_secs: 3,
        changed_nanos: 4,
    };
    let mut snapshot = Snapshot {
        schema: SCHEMA,
        socket: socket.into(),
        identity: identity.clone(),
        instance_id: "daemon-one".into(),
        pid: std::process::id(),
        published_ms: 1000,
        anthropic: vec![],
        openai: vec![],
    };
    assert_eq!(
        snapshot_age(&snapshot, socket, &identity, 1001),
        Some(Duration::from_millis(1))
    );
    assert!(snapshot_age(&snapshot, socket, &identity, 999).is_none());
    assert!(snapshot_age(&snapshot, socket, &identity, 91_001).is_none());
    assert!(snapshot_age(&snapshot, Path::new("/other.sock"), &identity, 1001).is_none());
    snapshot.identity.inode += 1;
    assert!(snapshot_age(&snapshot, socket, &identity, 1001).is_none());
}

#[test]
fn private_reader_rejects_permissions_symlinks_and_oversize() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.path().join("snapshot.json");
    crate::storage::write_json_secret(&path, &serde_json::json!({"ok":true})).unwrap();
    assert!(read_private(&path).is_some());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(read_private(&path).is_none());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
    assert!(read_private(&path).is_none());
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(read_private(&link).is_none());
}

#[test]
fn bound_publisher_does_not_replace_new_socket_generation() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let mut publisher = AccountUsageStartupPublisher::new(&socket, "test-instance").unwrap();
    // Keep test artifacts inside the temporary directory, not global cache.
    publisher.path = dir.path().join("usage.json");
    let account = AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "test".into(),
        email: Some("private@example.test".into()),
        exhausted: false,
        primary_label: None,
        five_hour_ratio: Some(0.3),
        secondary_label: None,
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: None,
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    };
    publisher.publish(&[], &[account]).unwrap();
    let bytes = read_private(&publisher.path).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("private@example.test"));
    let (snapshot, _) = read_snapshot(&publisher.socket, &publisher.path).unwrap();
    assert_eq!(snapshot.openai[0].five_hour_ratio, Some(0.3));
    let second = dir.path().join("other.sock");
    let _other = UnixListener::bind(&second).unwrap();
    assert!(read_snapshot(&second, &publisher.path).is_none());
    std::fs::remove_file(&socket).unwrap();
    // Keep the old socket alive until replacement so its inode cannot be
    // recycled within the filesystem's timestamp resolution.
    let _replacement = UnixListener::bind(&socket).unwrap();
    drop(listener);
    publisher.publish(&[], &[]).unwrap();
    assert_eq!(read_private(&publisher.path).unwrap(), bytes);
    assert!(read_snapshot(&publisher.socket, &publisher.path).is_none());
}

#[test]
fn publisher_captures_generation_after_socket_permissions_are_finalized() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let _listener = UnixListener::bind(&socket).unwrap();
    let mut before_chmod = AccountUsageStartupPublisher::new(&socket, "before-chmod").unwrap();
    before_chmod.path = dir.path().join("old-usage.json");
    // Observe the chmod transition rather than assuming a fixed sleep
    // exceeds the filesystem's ctime resolution. The deadline diagnoses
    // a missing transition without allowing a hung test.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let current = loop {
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600)).unwrap();
        let current = socket_identity(&socket).unwrap();
        if current != before_chmod.identity {
            break current;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "chmod did not change the socket generation within five seconds"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(before_chmod.identity.inode, current.inode);
    assert_ne!(before_chmod.identity, current);
    before_chmod.publish(&[], &[]).unwrap();
    assert!(!before_chmod.path.exists());
    let mut publisher = AccountUsageStartupPublisher::new(&socket, "after-chmod").unwrap();
    publisher.path = dir.path().join("usage.json");
    publisher.publish(&[], &[]).unwrap();
    assert!(read_snapshot(&publisher.socket, &publisher.path).is_some());
}

#[test]
fn reset_boundary_discards_exhaustion_but_preserves_error() {
    let mut accounts = vec![AccountUsageSnapshot {
        additional_windows: vec![
            jcode_protocol::AccountUsageWindow {
                label: "Fable".into(),
                usage_ratio: 0.9,
                resets_at: Some("2026-01-01T00:00:00Z".into()),
            },
            jcode_protocol::AccountUsageWindow {
                label: "Future".into(),
                usage_ratio: 0.3,
                resets_at: Some("2099-01-01T00:00:00Z".into()),
            },
            jcode_protocol::AccountUsageWindow {
                label: "Invalid reset".into(),
                usage_ratio: 0.7,
                resets_at: Some("not-a-timestamp".into()),
            },
            jcode_protocol::AccountUsageWindow {
                label: "Unknown reset".into(),
                usage_ratio: 0.8,
                resets_at: None,
            },
        ],
        label: "test".into(),
        email: None,
        exhausted: true,
        primary_label: Some("5h".into()),
        five_hour_ratio: Some(1.0),
        secondary_label: Some("7d".into()),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: Some(0.5),
        resets_at: Some("2026-01-01T00:00:00Z".into()),
        error: Some("Usage unavailable".into()),
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    }];
    let reset = chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
        .unwrap()
        .timestamp_millis() as u64;
    discard_expired_windows(&mut accounts, reset - 1);
    assert_eq!(accounts[0].additional_windows.len(), 4);
    assert!(accounts[0].exhausted);
    discard_expired_windows(&mut accounts, reset);
    assert_eq!(accounts[0].additional_windows.len(), 3);
    assert_eq!(accounts[0].additional_windows[1].label, "Invalid reset");
    assert_eq!(accounts[0].additional_windows[2].label, "Unknown reset");
    assert_eq!(accounts[0].additional_windows[0].label, "Future");
    assert!(!accounts[0].exhausted);
    assert!(accounts[0].five_hour_ratio.is_none());
    assert!(accounts[0].seven_day_ratio.is_none());
    assert_eq!(accounts[0].error.as_deref(), Some("Usage unavailable"));
}
