// Purpose: Exercise custom paths, aliases, startup races, locks and dead socket removal.
// Invariants: Protect live listeners and other sockets and keep distinct final symlinks independently lockable.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-app-core/src/server/socket_handoff_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use super::reload_state::{ForeignMarkerPolicy, publish_reload_socket_ready};
#[cfg(unix)]
use super::socket::{
    daemon_lock_path_for, server_start_matches_existing_server, try_acquire_daemon_lock,
};
use super::{
    ReloadPhase, ReloadState, ReloadWaitStatus, await_reload_handoff, cleanup_socket_pair,
    clear_reload_marker, inspect_reload_wait_status, reload_marker_active, reload_marker_path,
    reload_process_alive, write_reload_state,
};
#[cfg(unix)]
use super::{connect_socket, reap_stale_socket_if_dead};
#[cfg(unix)]
use crate::transport::Listener;
use std::time::Duration;

#[test]
fn cleanup_custom_main_does_not_remove_another_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("custom.sock");
    std::fs::write(&other, b"other").unwrap();
    for (main, debug) in [
        ("custom-debug.sock", "custom-debug-debug.sock"),
        ("custom", "custom-debug"),
    ] {
        let main = dir.path().join(main);
        let debug = dir.path().join(debug);
        std::fs::write(&main, b"").unwrap();
        std::fs::write(&debug, b"").unwrap();
        cleanup_socket_pair(&main);
        assert!(!main.exists() && !debug.exists());
        assert_eq!(std::fs::read(&other).unwrap(), b"other");
    }
}

#[test]
fn cleanup_socket_pair_removes_main_and_debug_files() {
    let stamp = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let dir = std::env::temp_dir();
    let main = dir.join(format!("jcode-test-{}.sock", stamp));
    let debug = dir.join(format!("jcode-test-{}-debug.sock", stamp));

    std::fs::write(&main, b"").expect("create main socket placeholder");
    std::fs::write(&debug, b"").expect("create debug socket placeholder");

    cleanup_socket_pair(&main);

    assert!(!main.exists(), "main socket file should be removed");
    assert!(!debug.exists(), "debug socket file should be removed");
}

#[cfg(unix)]
#[tokio::test]
async fn connect_socket_preserves_refused_socket_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    let socket_path = temp.path().join("jcode.sock");

    super::socket::bind_stale_socket(&socket_path);

    let err = connect_socket(&socket_path)
        .await
        .expect_err("connect should fail once the listener is gone");
    assert!(
        err.to_string().contains("refused the connection"),
        "unexpected error: {err:#}"
    );
    assert!(
        socket_path.exists(),
        "connect_socket should not unlink the socket path on connection refusal"
    );
}

#[cfg(unix)]
#[test]
fn daemon_lock_serializes_server_processes() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let lock_path = daemon_lock_path_for(&temp.path().join("jcode.sock"));
    let first = try_acquire_daemon_lock(&lock_path)
        .expect("acquire first daemon lock")
        .expect("first daemon lock should succeed");
    let second = try_acquire_daemon_lock(&lock_path).expect("acquire second daemon lock");
    assert!(second.is_none(), "second daemon lock should fail");
    drop(first);

    // A child another test is starting may hold a copy until its exec.
    let third = (0..500)
        .find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            try_acquire_daemon_lock(&lock_path).expect("acquire third daemon lock")
        })
        .expect("third daemon lock should succeed after release");
    drop(third);

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn reap_stale_socket_removes_dead_socket_pair_and_lock() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let socket = temp.path().join("jcode.sock");
    let debug = temp.path().join("jcode-debug.sock");
    let lock = daemon_lock_path_for(&socket);

    // Simulate the post-upgrade/crash state: socket + debug + lock files left
    // behind, but no process is listening on the socket.
    std::fs::write(&socket, b"").expect("write stale socket");
    std::fs::write(&debug, b"").expect("write stale debug socket");
    std::fs::write(&lock, b"").expect("write stale lock");

    let reaped = reap_stale_socket_if_dead(&socket).await;
    assert!(reaped, "a dead socket with no listener should be reaped");
    assert!(!socket.exists(), "stale socket should be removed");
    assert!(!debug.exists(), "stale debug socket should be removed");
    assert!(!lock.exists(), "stale daemon lock should be removed");

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn reap_stale_socket_spares_live_listener() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let socket = temp.path().join("jcode.sock");
    // A live listener means a daemon is bound; reaping must be a no-op.
    let listener = Listener::bind(&socket).expect("bind listener");

    let reaped = reap_stale_socket_if_dead(&socket).await;
    assert!(!reaped, "a live listener must never be reaped");
    assert!(socket.exists(), "live socket must be left intact");

    drop(listener);
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn reap_stale_socket_spares_socket_when_lock_is_held() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let socket = temp.path().join("jcode.sock");
    std::fs::write(&socket, b"").expect("write stale-looking socket");

    // Hold the daemon lock, emulating a live daemon whose socket probe happens
    // to be momentarily unanswerable. The reaper must not unlink the socket.
    let lock_path = daemon_lock_path_for(&socket);
    let held = try_acquire_daemon_lock(&lock_path)
        .expect("acquire lock")
        .expect("lock should be free");

    let reaped = reap_stale_socket_if_dead(&socket).await;
    assert!(
        !reaped,
        "socket must be spared while the daemon lock is held"
    );
    assert!(
        socket.exists(),
        "socket must be left intact while lock is held"
    );

    drop(held);
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[test]
fn socket_override_is_reported_as_custom() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    let prev_socket = jcode_env::var_os("JCODE_SOCKET");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    crate::env::remove_var("JCODE_SOCKET");
    assert_eq!(super::socket_path(), super::default_socket_path());
    assert!(!super::socket_path_is_custom());

    // An override that resolves to the shared socket is not "custom": the
    // shared daemon owns that path, so nothing may start a second server there.
    crate::env::set_var("JCODE_SOCKET", temp.path().join("jcode.sock"));
    assert!(!super::socket_path_is_custom());

    crate::env::set_var("JCODE_SOCKET", temp.path().join("run-isolated.sock"));
    assert!(super::socket_path_is_custom());

    if let Some(prev_socket) = prev_socket {
        crate::env::set_var("JCODE_SOCKET", prev_socket);
    } else {
        crate::env::remove_var("JCODE_SOCKET");
    }
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

/// Spellings that resolve to the shared socket must not be treated as custom.
///
/// Comparing path spellings called a relative override or a symlinked parent
/// "custom", so `run` would start a *temporary* server on the shared socket:
/// other clients connect to it and then lose their server when the run exits
/// (review of #1768, finding 1). The daemon lock has to agree, or two daemons
/// could bind one socket under two spellings.
#[cfg(unix)]
#[test]
fn shared_socket_aliases_are_not_custom() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    let prev_socket = jcode_env::var_os("JCODE_SOCKET");
    let prev_cwd = std::env::current_dir().ok();

    // The runtime dir itself must be canonical: on macOS a tempdir lives under
    // /var -> /private/var, and the comparison resolves both sides anyway, but
    // keeping the baseline canonical makes the assertions below about *aliases*
    // rather than about the fixture.
    let runtime_dir = std::fs::canonicalize(temp.path()).expect("canonicalize tempdir");
    crate::env::set_var("JCODE_RUNTIME_DIR", &runtime_dir);
    let shared = runtime_dir.join("jcode.sock");

    // Alias 1: relative spelling, resolved against the current directory.
    std::env::set_current_dir(&runtime_dir).expect("cd into runtime dir");
    crate::env::set_var("JCODE_SOCKET", "jcode.sock");
    assert!(
        !super::socket_path_is_custom(),
        "a relative spelling of the shared socket must not be custom"
    );
    assert_eq!(
        daemon_lock_path_for(std::path::Path::new("jcode.sock")),
        runtime_dir.join("jcode-daemon.lock"),
        "a relative spelling must contend for the shared daemon lock"
    );

    // Alias 2: a `..` segment that cancels out.
    let dotted = runtime_dir.join("sub/../jcode.sock");
    std::fs::create_dir_all(runtime_dir.join("sub")).expect("create sub dir");
    crate::env::set_var("JCODE_SOCKET", &dotted);
    assert!(
        !super::socket_path_is_custom(),
        "a path with a cancelling .. segment must not be custom"
    );

    // Alias 3: symlinked parent directory pointing at the runtime dir.
    let link_parent = temp.path().join("link");
    std::os::unix::fs::symlink(&runtime_dir, &link_parent).expect("symlink runtime dir");
    let via_link = link_parent.join("jcode.sock");
    crate::env::set_var("JCODE_SOCKET", &via_link);
    assert!(
        !super::socket_path_is_custom(),
        "the shared socket reached through a symlinked parent must not be custom"
    );
    assert_eq!(
        daemon_lock_path_for(&via_link),
        runtime_dir.join("jcode-daemon.lock"),
        "a symlinked parent must contend for the shared daemon lock"
    );
    assert!(super::is_shared_socket(&via_link));

    // A genuinely different socket is still custom, and two spellings of it
    // share one lock.
    let isolated = runtime_dir.join("run-isolated.sock");
    crate::env::set_var("JCODE_SOCKET", &isolated);
    assert!(super::socket_path_is_custom());
    assert_eq!(
        daemon_lock_path_for(&link_parent.join("run-isolated.sock")),
        daemon_lock_path_for(&isolated),
        "two spellings of one custom socket must share a lock"
    );
    assert_ne!(
        daemon_lock_path_for(&isolated),
        daemon_lock_path_for(&shared)
    );

    if let Some(prev_cwd) = prev_cwd {
        let _ = std::env::set_current_dir(prev_cwd);
    }
    if let Some(prev_socket) = prev_socket {
        crate::env::set_var("JCODE_SOCKET", prev_socket);
    } else {
        crate::env::remove_var("JCODE_SOCKET");
    }
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[test]
fn daemon_lock_does_not_follow_the_final_socket_symlink() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    let runtime_dir = std::fs::canonicalize(temp.path()).expect("canonicalize tempdir");
    crate::env::set_var("JCODE_RUNTIME_DIR", &runtime_dir);

    // A stale socket, plus an alias path symlinked onto it.
    let target = runtime_dir.join("target.sock");
    std::fs::write(&target, b"").expect("write stale target socket");
    let alias = runtime_dir.join("alias.sock");
    std::os::unix::fs::symlink(&target, &alias).expect("symlink alias onto target");

    assert_ne!(
        daemon_lock_path_for(&alias),
        daemon_lock_path_for(&target),
        "the alias must not borrow the target's lock"
    );
    assert_eq!(
        daemon_lock_path_for(&alias),
        runtime_dir.join("alias.sock.daemon.lock")
    );

    // Both are custom, and each keeps its own lock, so a server on the target
    // path is not blocked by a server on the alias path.
    let alias_held = try_acquire_daemon_lock(&daemon_lock_path_for(&alias))
        .expect("acquire alias lock")
        .expect("alias lock should be free");
    let target_held = try_acquire_daemon_lock(&daemon_lock_path_for(&target))
        .expect("acquire target lock")
        .expect("target lock must be free while the alias lock is held");

    drop(target_held);
    drop(alias_held);
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

/// A custom `--socket` must get its own daemon lock. With a single
/// runtime-dir-wide lock, a second server could never start, which is why
/// `jcode run --socket X` had no way to ever get a listener on `X` (#1748).
#[cfg(unix)]
#[test]
fn daemon_lock_is_socket_scoped_for_custom_sockets() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    // Canonical fixture: lock paths are derived from the resolved socket, and
    // on macOS a tempdir under /var resolves to /private/var.
    let runtime_dir = std::fs::canonicalize(temp.path()).expect("canonicalize tempdir");
    crate::env::set_var("JCODE_RUNTIME_DIR", &runtime_dir);

    let shared = runtime_dir.join("jcode.sock");
    let isolated = runtime_dir.join("run-isolated.sock");

    let shared_lock = daemon_lock_path_for(&shared);
    let isolated_lock = daemon_lock_path_for(&isolated);

    // The shared socket keeps the historical name so a daemon from an older
    // build still blocks a second shared daemon across an upgrade.
    assert_eq!(shared_lock, runtime_dir.join("jcode-daemon.lock"));
    assert_eq!(
        isolated_lock,
        runtime_dir.join("run-isolated.sock.daemon.lock")
    );

    // Both locks are holdable at once: the shared daemon keeps running while
    // an isolated server binds its own socket.
    let shared_held = try_acquire_daemon_lock(&shared_lock)
        .expect("acquire shared daemon lock")
        .expect("shared daemon lock should be free");
    let isolated_held = try_acquire_daemon_lock(&isolated_lock)
        .expect("acquire isolated daemon lock")
        .expect("isolated daemon lock should be free while the shared one is held");

    // Within one socket the lock is still exclusive.
    assert!(
        try_acquire_daemon_lock(&isolated_lock)
            .expect("re-acquire isolated daemon lock")
            .is_none(),
        "a second server on the same socket must still be rejected"
    );

    drop(isolated_held);
    drop(shared_held);
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

#[cfg(unix)]
#[test]
fn existing_server_start_errors_are_detected() {
    assert!(server_start_matches_existing_server(
        "Error: Another jcode server process is already running for runtime dir /run/user/1000"
    ));
    assert!(server_start_matches_existing_server(
        "Error: Another jcode server process is already running on socket /tmp/run.sock"
    ));
    assert!(server_start_matches_existing_server(
        "Error: Refusing to replace active server socket at /run/user/1000/jcode.sock"
    ));
    assert!(!server_start_matches_existing_server(
        "Error: failed to bind socket: permission denied"
    ));
}

#[path = "socket_handoff_tests.rs"]
mod handoff;
