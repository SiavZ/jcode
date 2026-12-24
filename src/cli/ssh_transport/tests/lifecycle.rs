// Purpose: Check startup, shutdown and reaping of owned SSH processes.
// Invariants: Child processes are local shell scripts.
// Outbound module/file tree:
// src/cli/ssh_transport/tests/lifecycle.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/ssh_transport/tests.rs
use super::*;

#[tokio::test]
async fn startup_timeout_kills_and_reaps_owned_process() {
    let directory = tempfile::tempdir().unwrap();
    let pid_file = directory.path().join("pid");
    let script = format!("echo $$ > '{}'; exec sleep 60", pid_file.display());
    let start = std::time::Instant::now();
    let result = SshConnection::spawn(shell(&script), Duration::from_millis(100)).await;
    let error = result.err().expect("must time out");
    assert!(format!("{error:#}").contains("timed out"));
    assert!(start.elapsed() < Duration::from_secs(3));
    let pid: i32 = std::fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(jcode_sys::kill(pid, 0).is_err(), "child must be reaped");
}

#[tokio::test]
async fn successful_connection_shutdown_reaps_child() {
    let script = format!("printf '{}'; exec sleep 60", hello());
    let mut connection = SshConnection::spawn(shell(&script), Duration::from_secs(2))
        .await
        .unwrap();
    let pid = connection.child.0.id().unwrap() as i32;
    assert_eq!(connection.handshake.protocol, PROTOCOL);
    connection.shutdown().await;
    assert!(jcode_sys::kill(pid, 0).is_err());
}

#[tokio::test]
async fn delayed_reconnect_does_not_restart_the_handshake_budget() {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(25);
    tokio::time::sleep_until(deadline).await;
    let mut connection = SshConnection::spawn_process(shell("exec sleep 60")).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(1), connection.establish(deadline)).await;
    connection.shutdown().await;
    assert!(
        result
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
}

#[tokio::test]
async fn cancelled_handshake_retains_child_for_explicit_reaping() {
    let mut connection = SshConnection::spawn_process(shell("exec sleep 60")).unwrap();
    let pid = connection.child.0.id().unwrap() as i32;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(20),
            connection.establish(tokio::time::Instant::now() + STARTUP_TIMEOUT)
        )
        .await
        .is_err()
    );
    connection.shutdown().await;
    assert!(jcode_sys::kill(pid, 0).is_err());
}

#[tokio::test]
async fn guard_drop_removes_private_socket_and_signals_children() {
    use std::os::unix::fs::PermissionsExt;
    let directory = private_directory().unwrap();
    let root = directory.path().to_path_buf();
    assert_eq!(
        std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let socket = root.join("native.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (stop, mut stopped) = watch::channel(false);
    let guard = NativeSsh {
        _directory: directory,
        socket: socket.clone(),
        host: "test".into(),
        handshake: serde_json::from_str(&hello()).unwrap(),
        stop,
        manager: None,
    };
    assert!(socket.exists());
    drop(guard);
    assert!(!socket.exists());
    assert!(!root.exists());
    stopped.changed().await.unwrap();
    assert!(*stopped.borrow());
    drop(listener);
}

#[tokio::test]
async fn explicit_close_waits_for_child_reaping_and_is_idempotent() {
    let mut child = SshConnection::spawn(
        shell(&format!("printf '{}'; exec sleep 60", hello())),
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    let pid = child.child.0.id().unwrap() as i32;
    let directory = private_directory().unwrap();
    let socket = directory.path().join("native.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (stop, mut stopped) = watch::channel(false);
    let manager = tokio::spawn(async move {
        let _ = stopped.changed().await;
        child.shutdown().await;
        drop(listener);
    });
    let mut guard = NativeSsh {
        _directory: directory,
        socket: socket.clone(),
        host: "test".into(),
        handshake: serde_json::from_str(&hello()).unwrap(),
        stop,
        manager: Some(manager),
    };
    guard.close().await.unwrap();
    assert!(!socket.exists());
    assert!(jcode_sys::kill(pid, 0).is_err());
    guard.close().await.unwrap();
}

#[tokio::test]
async fn workspace_validation_rejects_empty_and_control_paths_before_ssh() {
    for path in ["", "bad\npath", "bad\0path"] {
        let error = NativeSsh::connect_with_workspace("test", "jcode", None, Some(path))
            .await
            .err()
            .expect("invalid path must fail");
        assert!(error.to_string().contains("remote working directory"));
    }
}

#[tokio::test]
async fn failed_startup_reports_bounded_stderr() {
    let error = SshConnection::spawn(
        shell("printf 'Host key verification failed' >&2; exit 255"),
        Duration::from_secs(2),
    )
    .await
    .err()
    .unwrap();
    assert!(format!("{error:#}").contains("Host key verification failed"));
    let script = format!(
        "i=0; while [ $i -lt 5000 ]; do printf 0123456789 >&2; i=$((i+1)); done; printf '{}' ; exec sleep 60",
        hello().trim_end()
    );
    // No newline ensures timeout after stderr has been fully drained.
    let error = SshConnection::spawn(shell(&script), Duration::from_millis(500))
        .await
        .err()
        .unwrap();
    assert!(format!("{error:#}").len() < STDERR_LIMIT + 1024);
}
