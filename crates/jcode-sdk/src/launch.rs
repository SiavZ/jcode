// Purpose: Launch a private bridge, track its daemon and clean up resources after startup failure or last drop.
// Invariants: Caller-owned homes survive cleanup. A failed launch preserves any daemon registered before launch.
// Outbound module/file tree:
// crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/launch/options.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/launch/tests.rs
// ├── crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-sdk/src/launch_tests.rs
// ├── crates/jcode-sdk/src/launch_upgrade.rs
// ├── crates/jcode-sdk/src/process.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tempfile [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/launch/tests.rs
// ├── crates/jcode-sdk/src/launch_credential_links.rs
// ├── crates/jcode-sdk/src/launch_tests.rs
// └── crates/jcode-sdk/src/lib.rs
//! Runtime startup and private jcode instances.
//!
//! [`ensure_runtime`] attaches applications to the user's shared runtime.
//! [`launch_instance`] instead creates an isolated runtime directory and state
//! home which the returned owner tears down on drop.

use crate::errors::{Error, ErrorKind, Result};
#[cfg(unix)]
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(unix)]
#[path = "launch_upgrade.rs"]
mod shared_upgrade;

mod options;
mod shared;
pub use options::{LaunchOptions, Progress, WakeMode};
#[cfg(test)]
use shared::shared_bridge_launch;
pub use shared::{ensure_runtime, socket_accepts, wait_for_socket};

/// A running private instance. Dropping it stops both bridge and daemon, then
/// removes an SDK-created temporary home. Caller-supplied homes are preserved.
pub struct LaunchedInstance {
    pub socket_path: PathBuf,
    pub jcode_home: PathBuf,
    runtime_dir: PathBuf,
    child: Mutex<Option<Child>>,
    ephemeral: bool,
    cleanup_timeout: Duration,
    stopped: AtomicBool,
}

impl LaunchedInstance {
    fn shutdown(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }

        stop_instance_daemon(&self.jcode_home, &self.runtime_dir);
        if let Ok(mut slot) = self.child.lock()
            && let Some(mut child) = slot.take()
        {
            terminate_child(&mut child);
        }
        if self.ephemeral {
            remove_ephemeral_home(&self.jcode_home, self.cleanup_timeout);
        }
    }
}

impl Drop for LaunchedInstance {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Start an isolated daemon and API bridge and return once its socket accepts.
/// The instance runs the launching binary and never auto-updates, so it stays on that jcode version.
pub fn launch_instance(options: &LaunchOptions) -> Result<LaunchedInstance> {
    let user_home = std::path::absolute(user_jcode_home()).map_err(launch_io)?;
    let global_home = std::path::absolute(
        jcode_env::var_os("JCODE_GLOBAL_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| user_home.clone()),
    )
    .map_err(launch_io)?;
    let ephemeral = options.jcode_home.is_none();
    let jcode_home = match &options.jcode_home {
        Some(path) => {
            fs::create_dir_all(path).map_err(launch_io)?;
            path.clone()
        }
        None => tempfile::Builder::new()
            .prefix("jcode-sdk-instance-")
            .tempdir()
            .map_err(launch_io)?
            .keep(),
    };
    set_owner_only_dir(&jcode_home)?;

    let runtime_dir = jcode_home.join("run");
    fs::create_dir_all(&runtime_dir).map_err(launch_io)?;
    set_owner_only_dir(&runtime_dir)?;
    let socket_path = runtime_dir.join("jcode-api.sock");
    for stale in [
        "jcode-api.sock",
        "jcode.sock",
        "jcode-debug.sock",
        "jcode.sock.hash",
    ] {
        let _ = fs::remove_file(runtime_dir.join(stale));
    }

    let cleanup_on_error = || {
        if ephemeral {
            remove_ephemeral_home(&jcode_home, Duration::ZERO);
        }
    };
    if options.inherit_logins
        && let Err(error) = inherit_credentials(&user_home, &jcode_home)
    {
        cleanup_on_error();
        return Err(error);
    }

    // A caller-supplied home may already register a daemon for this runtime
    // directory. Record it so a failed launch never stops a daemon it did not start.
    let registered_before = registered_daemon_pid(&jcode_home, &runtime_dir);

    let binary = options
        .binary
        .clone()
        .unwrap_or_else(|| PathBuf::from("jcode"));
    let mut command = jcode_env::command(&binary);
    crate::process::no_console_window(&mut command);
    command
        // `--no-update` turns off the bridge's own background update check, which
        // also runs for source builds.
        .args([
            OsStr::new("--no-update"),
            OsStr::new("api-bridge"),
            OsStr::new("--api-socket"),
        ])
        .arg(&socket_path)
        .current_dir(
            options
                .working_dir
                .as_deref()
                .unwrap_or_else(|| Path::new(".")),
        )
        .env("JCODE_HOME", &jcode_home)
        .env("JCODE_RUNTIME_DIR", &runtime_dir)
        .env("JCODE_API_SOCKET", &socket_path)
        .env("JCODE_SOCKET", runtime_dir.join("jcode.sock"))
        // An empty private home always looks out of date, so the release updater
        // would replace and restart the runtime mid-session: the client's turn fails
        // and the restarted server is orphaned. The variable is inherited by every
        // jcode process the instance spawns (argv is not), so it keeps the release
        // auto-installer off in those too. The shared runtime still updates.
        .env("JCODE_NO_AUTO_UPDATE", "1")
        .envs(options.env.iter())
        // Global agent defaults belong to the user's home even when callers
        // provide other per-instance environment overrides.
        .env("JCODE_GLOBAL_HOME", global_home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(if options.inherit_stderr {
            Stdio::inherit()
        } else {
            Stdio::piped()
        });
    if let Some(swarm_model) = options.swarm_model.as_deref() {
        command.env("JCODE_SWARM_MODEL", swarm_model);
    }
    if let Some(wake_mode) = options.wake_mode {
        command.env("JCODE_WAKE_MODE", wake_mode.as_str());
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(cause) => {
            cleanup_on_error();
            let message = if cause.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "could not run `{}`: jcode is not installed, or not on PATH. Install it from https://jcode.sh, or pass `binary` with its full path.",
                    binary.display()
                )
            } else {
                format!("could not run `{}`: {cause}", binary.display())
            };
            return Err(Error::new(ErrorKind::JcodeNotFound, message));
        }
    };
    let stderr = std::sync::Arc::new(Mutex::new(String::new()));
    let mut stderr_reader = child.stderr.take().map(|mut pipe| {
        let stderr = std::sync::Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 1024];
            while let Ok(count) = pipe.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                if let Ok(mut captured) = stderr.lock() {
                    captured.push_str(&String::from_utf8_lossy(&chunk[..count]));
                    if captured.len() > 4000 {
                        let mut keep_from = captured.len() - 4000;
                        while !captured.is_char_boundary(keep_from) {
                            keep_from += 1;
                        }
                        captured.drain(..keep_from);
                    }
                }
            }
        })
    });

    let deadline = Instant::now() + options.startup_timeout;
    while Instant::now() < deadline {
        if socket_accepts(&socket_path) {
            return Ok(LaunchedInstance {
                socket_path,
                jcode_home,
                runtime_dir,
                child: Mutex::new(Some(child)),
                ephemeral,
                cleanup_timeout: options.cleanup_timeout,
                stopped: AtomicBool::new(false),
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // The daemon is a separate process the bridge spawned, so the bridge
                // exiting does not stop it. Stop it before joining stderr: a daemon
                // that inherited the pipe would keep the reader blocked.
                stop_daemon_started_by_failed_launch(&jcode_home, &runtime_dir, registered_before);
                if let Some(reader) = stderr_reader.take() {
                    let _ = reader.join();
                }
                let stderr = stderr.lock().map(|value| value.clone()).unwrap_or_default();
                cleanup_on_error();
                return Err(Error::new(
                    ErrorKind::StartupFailed,
                    format!(
                        "jcode exited during startup ({status}){}",
                        stderr_suffix(&stderr)
                    ),
                ));
            }
            Ok(None) => {}
            Err(cause) => {
                stop_daemon_started_by_failed_launch(&jcode_home, &runtime_dir, registered_before);
                terminate_child(&mut child);
                cleanup_on_error();
                return Err(Error::new(ErrorKind::StartupFailed, cause.to_string()));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    stop_daemon_started_by_failed_launch(&jcode_home, &runtime_dir, registered_before);
    terminate_child(&mut child);
    if let Some(reader) = stderr_reader.take() {
        let _ = reader.join();
    }
    let stderr = stderr.lock().map(|value| value.clone()).unwrap_or_default();
    cleanup_on_error();
    Err(Error::new(
        ErrorKind::StartupTimeout,
        format!(
            "jcode did not create its API socket at {} within {:?}{}",
            socket_path.display(),
            options.startup_timeout,
            stderr_suffix(&stderr)
        ),
    ))
}

#[path = "launch_credential_links.rs"]
mod credential_links;
use credential_links::set_owner_only_dir;
pub use credential_links::{inherit_credentials, user_app_config_dir, user_jcode_home};

/// Locate a sibling executable next to our own, falling back to `$PATH`.
fn sibling_exe(name: &str) -> PathBuf {
    sibling_exe_next_to(std::env::current_exe().ok().as_deref(), name)
}

fn sibling_exe_next_to(current: Option<&Path>, name: &str) -> PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    current
        .and_then(|exe| exe.parent().map(|dir| dir.join(&name)))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn check_menubar(binary: &Path) -> std::io::Result<std::process::ExitStatus> {
    jcode_env::command(binary)
        .args(["--no-selfdev", "--no-update", "menubar", "--ensure"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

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
fn stop_instance_daemon(home: &Path, runtime_dir: &Path) {
    if let Some(pid) = read_daemon_pid(home, runtime_dir) {
        stop_daemon_pid(pid);
    }
}

/// Pid of a daemon already registered for this runtime directory before the
/// launch started. A failed launch must not stop that daemon.
#[cfg(unix)]
fn registered_daemon_pid(home: &Path, runtime_dir: &Path) -> Option<i32> {
    read_daemon_pid(home, runtime_dir)
}

/// Stop the daemon a failed launch registered. A daemon that was already
/// registered before the launch belongs to someone else and is left alone.
#[cfg(unix)]
fn stop_daemon_started_by_failed_launch(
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
fn registered_daemon_pid(_home: &Path, _runtime_dir: &Path) -> Option<i32> {
    None
}

#[cfg(not(unix))]
fn stop_daemon_started_by_failed_launch(
    _home: &Path,
    _runtime_dir: &Path,
    _registered_before: Option<i32>,
) {
}

#[cfg(not(unix))]
fn stop_instance_daemon(_home: &Path, _runtime_dir: &Path) {}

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
fn process_exists(pid: i32) -> bool {
    // Signal 0 only probes whether the numeric pid exists.
    jcode_sys::kill(pid, 0).is_ok()
}

#[cfg(unix)]
fn terminate_child(child: &mut Child) {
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
fn terminate_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    // std's Windows Child::kill uses TerminateProcess. There is no portable
    // graceful signal equivalent, so terminate immediately and reap it.
    let _ = child.kill();
    let _ = child.wait();
}

fn remove_ephemeral_home(home: &Path, timeout: Duration) {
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

fn stderr_suffix(stderr: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(":\n{trimmed}")
    }
}

fn launch_io(error: std::io::Error) -> Error {
    Error::new(ErrorKind::LaunchFailed, error.to_string())
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod executable_tests;

/// Write an executable `/bin/sh` fake runtime whose body is `script`, and run
/// it once before any timed launch. macOS assesses every new executable on its
/// first exec in one system-wide queue shared with all other fresh binaries
/// (parallel tests, cargo build scripts); under load that wait outlasts a short
/// startup timeout, so the fake never ran and the test failed at random.
#[cfg(all(test, unix))]
fn write_fake_runtime(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(
        path,
        format!("#!/bin/sh\n[ -n \"$JCODE_FAKE_PREWARM\" ] && exit 0\n{script}\n"),
    )
    .expect("write fake runtime");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .expect("make fake runtime executable");
    let status = jcode_env::command(path)
        .env("JCODE_FAKE_PREWARM", "1")
        .status()
        .expect("prewarm fake runtime");
    assert!(status.success(), "fake runtime prewarm failed: {status}");
}

#[cfg(all(test, unix))]
mod tests;
