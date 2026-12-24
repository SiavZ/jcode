// Purpose: Stop the bridge and its daemon and remove an ephemeral home.
// Invariants: Only the daemon registered for this instance is signalled.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch/teardown.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/launch/teardown.rs
// └── crates/jcode-sdk/src/launch.rs
#[cfg(unix)]
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

#[cfg(unix)]
fn read_daemon_pid(home: &Path, runtime_dir: &Path) -> Option<i32> {
    let raw = fs::read(home.join("servers.json")).ok()?;
    let registry: Value = serde_json::from_slice(&raw).ok()?;
    let socket = runtime_dir.join("jcode.sock");
    registry.as_object()?.values().find_map(|entry| {
        let entry = entry.as_object()?;
        if Path::new(entry.get("socket")?.as_str()?) != socket {
            return None;
        }
        let pid = i32::try_from(entry.get("pid")?.as_i64()?).ok()?;
        (pid > 1).then_some(pid)
    })
}

#[cfg(unix)]
pub(super) fn stop_instance_daemon(home: &Path, runtime_dir: &Path) {
    if let Some(pid) = read_daemon_pid(home, runtime_dir) {
        stop_daemon_pid(pid);
    }
}

/// Pid of a daemon already registered for this runtime directory before the
/// launch started. A failed launch must not stop that daemon.
#[cfg(unix)]
pub(super) fn registered_daemon_pid(home: &Path, runtime_dir: &Path) -> Option<i32> {
    read_daemon_pid(home, runtime_dir)
}

/// Stop the daemon a failed launch registered. A daemon that was already
/// registered before the launch belongs to someone else and is left alone.
#[cfg(unix)]
pub(super) fn stop_daemon_started_by_failed_launch(
    home: &Path,
    runtime_dir: &Path,
    registered_before: Option<i32>,
) {
    if let Some(pid) = read_daemon_pid(home, runtime_dir)
        && Some(pid) != registered_before
    {
        stop_daemon_pid(pid);
    }
}

#[cfg(unix)]
fn stop_daemon_pid(pid: i32) {
    signal_process_group(pid, libc::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if !process_exists(pid) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    signal_process_group(pid, libc::SIGKILL);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && process_exists(pid) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(not(unix))]
pub(super) fn registered_daemon_pid(_home: &Path, _runtime_dir: &Path) -> Option<i32> {
    None
}

#[cfg(not(unix))]
pub(super) fn stop_daemon_started_by_failed_launch(
    _home: &Path,
    _runtime_dir: &Path,
    _registered_before: Option<i32>,
) {
}

#[cfg(not(unix))]
pub(super) fn stop_instance_daemon(_home: &Path, _runtime_dir: &Path) {}

#[cfg(unix)]
fn signal_process_group(pid: i32, signal: i32) {
    if jcode_sys::kill_group(pid, signal).is_err()
        && let Err(error) = jcode_sys::kill(pid, signal)
        && error.raw_os_error() != Some(libc::ESRCH)
    {
        eprintln!("jcode SDK could not signal the daemon: {error}");
    }
}

#[cfg(unix)]
pub(super) fn process_exists(pid: i32) -> bool {
    // Signal 0 only probes whether the numeric pid exists.
    jcode_sys::kill(pid, 0).is_ok()
}

#[cfg(unix)]
pub(super) fn terminate_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    // The child id came from `std::process::Child` and is live here.
    if let Err(error) = jcode_sys::kill(child.id() as i32, libc::SIGTERM)
        && error.raw_os_error() != Some(libc::ESRCH)
    {
        eprintln!("jcode SDK could not terminate the bridge gracefully: {error}");
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(unix))]
pub(super) fn terminate_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    // std's Windows Child::kill uses TerminateProcess. There is no portable
    // graceful signal equivalent, so terminate immediately and reap it.
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn remove_ephemeral_home(home: &Path, timeout: Duration) {
    let Some(name) = home.file_name().and_then(OsStr::to_str) else {
        return;
    };
    if home.parent() != Some(std::env::temp_dir().as_path())
        || !name.starts_with("jcode-sdk-instance-")
    {
        return;
    }
    let deadline = Instant::now() + timeout;
    loop {
        let _ = fs::remove_dir_all(home);
        if !home.exists() || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
