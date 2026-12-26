// Purpose: Exercise marker ownership and handoff status with live sockets and changing process state.
// Invariants: Advance a custom daemon's own marker while preserving foreign markers under the preserve policy.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket_handoff_tests.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/socket_start.rs
// ├── crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// The final path component must be taken as written, never followed.
///
/// Binding unlinks and recreates that component, so a socket path that happens
/// to be a symlink to another socket ends up owning its own, distinct socket.
/// Resolving through the link made the server lock the *target's* file and then
/// publish a different socket, so a later server on the target path was
/// rejected with "already running" while nothing listened there (review of
/// #1768, finding 2).
/// A custom-socket server reloads itself too, and on Unix the exec keeps the
/// same pid, so it must still advance its *own* marker to `SocketReady`.
/// Suppressing the publish for custom sockets outright left the marker stuck
/// in `Starting`, and the reloaded server rejected new messages until it
/// expired (review of #1768, "Custom reloads keep clients waiting").
#[test]
fn own_reload_marker_is_published_even_when_foreign_markers_are_preserved() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let current = std::process::id();
    write_reload_state("req-own", "hash-own", ReloadPhase::Starting, None);

    publish_reload_socket_ready(ForeignMarkerPolicy::Preserve);

    let state = ReloadState::load().expect("own marker must survive the publish");
    assert_eq!(
        state.phase,
        ReloadPhase::SocketReady,
        "a server must advance its own marker regardless of the foreign-marker policy"
    );
    assert_eq!(state.pid, current);

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

/// The mirror case: a marker owned by a *different* live process is left
/// alone, so a custom-socket server cannot erase the shared daemon's in-flight
/// `Starting` state.
#[test]
fn foreign_reload_marker_is_preserved_under_the_preserve_policy() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let foreign_pid = std::process::id().wrapping_add(1).max(1);
    ReloadState {
        request_id: "req-foreign".to_string(),
        hash: "hash-foreign".to_string(),
        phase: ReloadPhase::Starting,
        pid: foreign_pid,
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    publish_reload_socket_ready(ForeignMarkerPolicy::Preserve);
    let preserved = ReloadState::load().expect("foreign marker must be preserved");
    assert_eq!(preserved.phase, ReloadPhase::Starting);
    assert_eq!(preserved.pid, foreign_pid);

    // And the shared daemon is still allowed to clean it up.
    publish_reload_socket_ready(ForeignMarkerPolicy::MayClear);
    assert!(
        ReloadState::load().is_none(),
        "the shared socket's server must still clear a stale foreign marker"
    );

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}
#[test]
fn reload_marker_active_expires_stale_marker() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let marker = reload_marker_path();
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    write_reload_state("test-request", "test-hash", ReloadPhase::Starting, None);
    assert!(reload_marker_active(Duration::from_secs(30)));
    std::thread::sleep(Duration::from_millis(5));
    assert!(!reload_marker_active(Duration::ZERO));
    assert!(!marker.exists(), "stale reload marker should be cleaned up");

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn reload_marker_active_for_recent_socket_ready_marker() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    write_reload_state("test-request", "test-hash", ReloadPhase::SocketReady, None);
    assert!(reload_marker_active(Duration::from_secs(30)));

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn publish_reload_socket_ready_updates_current_process_marker() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    write_reload_state(
        "test-request",
        "test-hash",
        ReloadPhase::Starting,
        Some("detail".to_string()),
    );
    publish_reload_socket_ready(ForeignMarkerPolicy::MayClear);

    let state = ReloadState::load().expect("reload state should exist");
    assert_eq!(state.phase, ReloadPhase::SocketReady);
    assert_eq!(state.request_id, "test-request");
    assert_eq!(state.hash, "test-hash");
    assert_eq!(state.detail.as_deref(), Some("detail"));

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn publish_reload_socket_ready_clears_marker_for_foreign_pid() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    ReloadState {
        request_id: "test-request".to_string(),
        hash: "test-hash".to_string(),
        phase: ReloadPhase::Starting,
        pid: std::process::id().saturating_add(1_000_000),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    publish_reload_socket_ready(ForeignMarkerPolicy::MayClear);
    assert!(
        ReloadState::load().is_none(),
        "foreign reload marker should be cleared"
    );

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[tokio::test]
async fn inspect_reload_wait_status_reports_ready_for_socket_ready_marker() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    write_reload_state("test-request", "test-hash", ReloadPhase::SocketReady, None);

    let socket_path = temp.path().join("missing.sock");
    let status = inspect_reload_wait_status(&socket_path, Duration::from_secs(30), None).await;
    assert_eq!(status, ReloadWaitStatus::Ready);

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn inspect_reload_wait_status_keeps_waiting_while_starting_marker_is_active_even_if_socket_is_live()
 {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    ReloadState {
        request_id: "test-request".to_string(),
        hash: "test-hash".to_string(),
        phase: ReloadPhase::Starting,
        pid: std::process::id(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    let socket_path = temp.path().join("jcode.sock");
    let _listener = Listener::bind(&socket_path).expect("bind listener");

    let status = inspect_reload_wait_status(&socket_path, Duration::from_secs(30), None).await;
    assert_eq!(
        status,
        ReloadWaitStatus::Waiting {
            pid: Some(std::process::id())
        }
    );

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[tokio::test]
async fn wait_for_reload_handoff_event_returns_promptly_when_no_event_arrives() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let socket_path = temp.path().join("missing.sock");
    let started = std::time::Instant::now();
    crate::server::wait_for_reload_handoff_event(Some(std::process::id()), &socket_path).await;
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "reload handoff event wait should be a bounded edge wait, not an indefinite block"
    );

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[tokio::test]
async fn inspect_reload_wait_status_reports_idle_without_marker_or_listener() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("missing.sock");

    let status = inspect_reload_wait_status(&socket_path, Duration::from_secs(30), None).await;
    assert_eq!(status, ReloadWaitStatus::Idle);
}

#[tokio::test]
async fn inspect_reload_wait_status_uses_last_known_pid_when_marker_missing() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("missing.sock");

    let status = inspect_reload_wait_status(
        &socket_path,
        Duration::from_secs(30),
        Some(std::process::id()),
    )
    .await;
    assert_eq!(
        status,
        ReloadWaitStatus::Waiting {
            pid: Some(std::process::id())
        }
    );
}

#[tokio::test]
async fn inspect_reload_wait_status_reports_failed_when_reload_pid_is_dead() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());
    let dead_pid = std::process::id().saturating_add(1_000_000);
    assert!(
        !reload_process_alive(dead_pid),
        "test requires a definitely-dead pid"
    );

    ReloadState {
        request_id: "test-request".to_string(),
        hash: "test-hash".to_string(),
        phase: ReloadPhase::Starting,
        pid: dead_pid,
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    let socket_path = temp.path().join("missing.sock");
    let status = inspect_reload_wait_status(&socket_path, Duration::from_secs(30), None).await;
    assert!(matches!(status, ReloadWaitStatus::Failed(Some(_))));

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[tokio::test]
async fn await_reload_handoff_returns_ready_after_marker_transition() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    ReloadState {
        request_id: "test-request".to_string(),
        hash: "test-hash".to_string(),
        phase: ReloadPhase::Starting,
        pid: std::process::id(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        write_reload_state("test-request", "test-hash", ReloadPhase::SocketReady, None);
    });

    let socket_path = temp.path().join("missing.sock");
    let status = tokio::time::timeout(
        Duration::from_secs(2),
        await_reload_handoff(&socket_path, Duration::from_secs(30)),
    )
    .await
    .expect("await reload handoff should finish");
    assert_eq!(status, ReloadWaitStatus::Ready);

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[tokio::test]
async fn await_reload_handoff_returns_failed_after_marker_transition() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    ReloadState {
        request_id: "test-request".to_string(),
        hash: "test-hash".to_string(),
        phase: ReloadPhase::Starting,
        pid: std::process::id(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();

    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        write_reload_state(
            "test-request",
            "test-hash",
            ReloadPhase::Failed,
            Some("boom".to_string()),
        );
    });

    let socket_path = temp.path().join("missing.sock");
    let status = tokio::time::timeout(
        Duration::from_secs(2),
        await_reload_handoff(&socket_path, Duration::from_secs(30)),
    )
    .await
    .expect("await reload handoff should finish");
    assert_eq!(status, ReloadWaitStatus::Failed(Some("boom".to_string())));

    clear_reload_marker();
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

/// A start that stalls before it takes the daemon lock was forgotten when the
/// caller gave up, so every retry left one more child stuck in startup.
#[cfg(unix)]
#[tokio::test]
async fn unfinished_server_start_is_not_duplicated() {
    let _guard = crate::storage::lock_test_env();
    let _socket = jcode_env::EnvVarGuard::capture("JCODE_SOCKET");
    let temp = tempfile::tempdir().expect("tempdir");
    let started = temp.path().join("started");
    let release = temp.path().join("release");
    // Stands in for a `jcode serve` stuck in startup: it records its pid, then
    // waits for `release` (20s at most, so a failed run leaves nothing behind).
    let stalled = r#"echo $$ >> "$0"; i=0; while [ ! -e "$1" ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done"#;
    let attempt = async |socket: &str| {
        super::super::set_socket_path(temp.path().join(socket).to_str().expect("utf8 path"));
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", stalled]).arg(&started).arg(&release);
        cmd.stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        // The caller gives up first, as `api --stdio` does on its start timeout.
        let _ = tokio::time::timeout(
            Duration::from_millis(500),
            super::super::socket::spawn_server_notify(&mut cmd),
        )
        .await;
    };
    // How many starts there were, once there are `least`.
    let starts = async |least: usize| {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        loop {
            let pids = std::fs::read_to_string(&started).unwrap_or_default();
            let count = pids.lines().count();
            if count >= least || tokio::time::Instant::now() > deadline {
                return count;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };

    attempt("a.sock").await;
    assert_eq!(starts(1).await, 1);
    attempt("a.sock").await;
    assert_eq!(
        starts(1).await,
        1,
        "a retry started a second server while the first was still starting"
    );
    attempt("b.sock").await;
    assert_eq!(
        starts(2).await,
        2,
        "a start on another socket must not be held back"
    );
    std::fs::write(&release, b"").expect("release the stalled starts");
    // The released start takes a while to exit, and holds back others until then.
    let next = async {
        while starts(0).await < 3 {
            attempt("b.sock").await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), next)
        .await
        .expect("a start that exited must not block the next one");
}
