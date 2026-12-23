// Purpose: Observe marker state, process liveness and socket readiness until a reload settles.
// Invariants: Honor active and failed markers before listener probes and bound each platform wait for a state change.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_readiness.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/reload_state_tests.rs
// └── crates/jcode-app-core/src/server/socket_handoff_tests.rs
use super::*;
use crate::server::{has_live_listener, is_server_ready};
use std::time::Duration;

#[cfg(target_os = "linux")]
const RELOAD_HANDOFF_EVENT_POLL_MS: i32 = 100;

pub fn reload_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    #[cfg(unix)]
    {
        match jcode_sys::kill(pid as i32, 0) {
            Ok(()) => true,
            Err(err) => err.raw_os_error() == Some(libc::EPERM),
        }
    }

    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadWaitStatus {
    Ready,
    Waiting { pid: Option<u32> },
    Failed(Option<String>),
    Idle,
}

pub async fn inspect_reload_wait_status(
    socket_path: &std::path::Path,
    max_age: Duration,
    last_known_pid: Option<u32>,
) -> ReloadWaitStatus {
    if let Some(state) = recent_reload_state(max_age) {
        let status = match state.phase {
            ReloadPhase::SocketReady => ReloadWaitStatus::Ready,
            ReloadPhase::Failed => ReloadWaitStatus::Failed(state.detail),
            ReloadPhase::Starting => {
                if reload_process_alive(state.pid) {
                    ReloadWaitStatus::Waiting {
                        pid: Some(state.pid),
                    }
                } else {
                    ReloadWaitStatus::Failed(Some(format!(
                        "reload process {} exited before becoming ready",
                        state.pid
                    )))
                }
            }
        };
        crate::logging::info(&format!(
            "inspect_reload_wait_status: socket {} marker-driven status={:?} (last_known_pid={:?}, state={})",
            socket_path.display(),
            status,
            last_known_pid,
            reload_state_summary(max_age)
        ));
        return status;
    }

    if is_server_ready(socket_path).await || has_live_listener(socket_path).await {
        if last_known_pid.is_some() {
            crate::logging::info(&format!(
                "inspect_reload_wait_status: socket {} is ready/live without active marker (last_known_pid={:?}, state={})",
                socket_path.display(),
                last_known_pid,
                reload_state_summary(max_age)
            ));
        }
        return ReloadWaitStatus::Ready;
    }

    if let Some(pid) = last_known_pid {
        if reload_process_alive(pid) {
            crate::logging::info(&format!(
                "inspect_reload_wait_status: socket {} waiting on last known pid {} without marker",
                socket_path.display(),
                pid
            ));
            return ReloadWaitStatus::Waiting { pid: Some(pid) };
        }
        crate::logging::warn(&format!(
            "inspect_reload_wait_status: socket {} last known pid {} is no longer alive and no reload marker remains",
            socket_path.display(),
            pid
        ));
    }

    if last_known_pid.is_some() {
        crate::logging::info(&format!(
            "inspect_reload_wait_status: socket {} is idle after previous reload wait state",
            socket_path.display()
        ));
    }
    ReloadWaitStatus::Idle
}

pub async fn await_reload_handoff(
    socket_path: &std::path::Path,
    max_age: Duration,
) -> ReloadWaitStatus {
    let mut last_known_pid = None;
    crate::logging::info(&format!(
        "await_reload_handoff: begin socket={} max_age_ms={} state={}",
        socket_path.display(),
        max_age.as_millis(),
        reload_state_summary(max_age)
    ));

    loop {
        match inspect_reload_wait_status(socket_path, max_age, last_known_pid).await {
            ReloadWaitStatus::Waiting { pid } => {
                last_known_pid = pid;
                crate::logging::info(&format!(
                    "await_reload_handoff: waiting for reload event socket={} pid={:?}",
                    socket_path.display(),
                    pid
                ));
                wait_for_reload_handoff_event(pid, socket_path).await;
            }
            other => {
                crate::logging::info(&format!(
                    "await_reload_handoff: completed socket={} result={:?} state={}",
                    socket_path.display(),
                    other,
                    reload_state_summary(max_age)
                ));
                return other;
            }
        }
    }
}

pub async fn wait_for_reload_handoff_event(
    reloading_pid: Option<u32>,
    socket_path: &std::path::Path,
) {
    crate::logging::info(&format!(
        "wait_for_reload_handoff_event: start socket={} pid={:?}",
        socket_path.display(),
        reloading_pid
    ));
    #[cfg(target_os = "linux")]
    {
        let marker_path = reload_marker_path();
        let socket_path = socket_path.to_path_buf();
        if let Err(error) = tokio::task::spawn_blocking(move || {
            wait_for_reload_handoff_event_blocking(&marker_path, &socket_path, reloading_pid)
        })
        .await
        {
            crate::logging::warn(&format!("Reload handoff watcher failed: {error}"));
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    crate::logging::info(&format!(
        "wait_for_reload_handoff_event: wake socket={} pid={:?}",
        socket_path.display(),
        reloading_pid
    ));
}

#[cfg(target_os = "linux")]
fn wait_for_reload_handoff_event_blocking(
    marker_path: &std::path::Path,
    socket_path: &std::path::Path,
    reloading_pid: Option<u32>,
) {
    use std::collections::HashSet;
    let mut watch_paths: HashSet<std::path::PathBuf> = HashSet::new();
    if let Some(parent) = marker_path.parent() {
        watch_paths.insert(parent.to_path_buf());
    }
    if let Some(parent) = socket_path.parent() {
        watch_paths.insert(parent.to_path_buf());
    }
    if let Some(pid) = reloading_pid {
        let proc_path = std::path::PathBuf::from(format!("/proc/{pid}"));
        if proc_path.exists() {
            watch_paths.insert(proc_path);
        }
    }

    if watch_paths.is_empty() {
        crate::logging::warn("wait_for_reload_handoff_event_blocking: no watch paths available");
        return;
    }

    crate::logging::info(&format!(
        "wait_for_reload_handoff_event_blocking: marker={} socket={} pid={:?} watch_paths={:?}",
        marker_path.display(),
        socket_path.display(),
        reloading_pid,
        watch_paths
    ));

    let inotify = match jcode_sys::Inotify::new() {
        Ok(inotify) => inotify,
        Err(err) => {
            crate::logging::warn(&format!(
                "wait_for_reload_handoff_event_blocking: inotify_init1 failed: {} ({})",
                err,
                crate::util::process_fd_diagnostic_snapshot()
            ));
            return;
        }
    };

    let mask = libc::IN_CREATE
        | libc::IN_MOVED_TO
        | libc::IN_ATTRIB
        | libc::IN_MODIFY
        | libc::IN_CLOSE_WRITE
        | libc::IN_DELETE
        | libc::IN_MOVE_SELF
        | libc::IN_DELETE_SELF;

    let mut has_watch = false;
    for path in watch_paths {
        if inotify.add_watch(&path, mask).is_ok() {
            has_watch = true;
        }
    }

    if !has_watch {
        crate::logging::warn(
            "wait_for_reload_handoff_event_blocking: failed to register any inotify watches",
        );
        return;
    }

    loop {
        match jcode_sys::poll_pollin(&inotify, RELOAD_HANDOFF_EVENT_POLL_MS) {
            Ok(true) => {
                let mut buf = [0u8; 512];
                if let Err(error) = inotify.read_events(&mut buf) {
                    crate::logging::debug(&format!("Reload watch read failed: {error}"));
                }
                crate::logging::info(
                    "wait_for_reload_handoff_event_blocking: observed filesystem/process event",
                );
                break;
            }
            Ok(false) => {
                crate::logging::info(
                    "wait_for_reload_handoff_event_blocking: timed poll elapsed; rechecking reload state",
                );
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => {
                crate::logging::warn(&format!(
                    "wait_for_reload_handoff_event_blocking: poll failed: {}",
                    err
                ));
                break;
            }
        }
    }
}
