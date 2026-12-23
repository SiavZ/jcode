// Purpose: Probe process ownership and decide whether hosted work still prevents temporary shutdown.
// Invariants: Only hosted tasks count. Treat failed work probes conservatively and refuse idle reservation during delivery.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// └── crates/jcode-app-core/src/server/lifecycle/tests.rs
use std::time::Duration;

/// The queue and detached-task directory are shared between daemons. Only
/// pending work for sessions still hosted here can keep this daemon alive.
pub(super) fn has_pending_session_work(
    sessions: &[String],
    tasks: &crate::background::BackgroundTaskManager,
    scheduled: &[crate::ambient::ScheduledItem],
) -> bool {
    use crate::ambient::ScheduleTarget;
    scheduled.iter().any(|item| match &item.target {
        ScheduleTarget::Session { session_id } => sessions.contains(session_id),
        ScheduleTarget::Spawn { parent_session_id } => sessions.contains(parent_session_id),
        ScheduleTarget::Ambient => false,
    }) || sessions.iter().any(|id| {
        !tasks
            .persisted_detached_running_tasks_for_session(id)
            .is_empty()
    })
}

pub(super) async fn pending_session_work(sessions: &crate::server::SessionAgents) -> bool {
    let ids: Vec<_> = sessions.read().await.keys().cloned().collect();
    if ids.is_empty() {
        return false;
    }
    tokio::task::spawn_blocking(move || {
        let Ok(ambient) = crate::ambient::AmbientManager::new() else {
            return true;
        };
        has_pending_session_work(&ids, crate::background::global(), ambient.queue().items())
    })
    .await
    .unwrap_or(true)
}

pub(super) fn temporary_shutdown_due(
    per_run: bool,
    owner_gone: bool,
    idle: Option<Duration>,
    timeout_secs: u64,
) -> bool {
    // One-shot `run --socket` workers end with the command by design. A
    // serverless TUI can have other clients and workers sharing its socket.
    (owner_gone && !per_run)
        || idle.is_some_and(|elapsed| owner_gone || elapsed.as_secs() >= timeout_secs)
}

pub(super) fn reserve_temporary_shutdown(
    gate: &crate::runtime_activity::ActivityGate,
    clients: usize,
    live_worker: bool,
    delivery_pending: bool,
) -> Option<tokio::sync::OwnedRwLockWriteGuard<()>> {
    if !crate::server::idle_monitor_should_start(clients, live_worker) || delivery_pending {
        return None;
    }
    // Turns, in-process tools and detached callbacks hold reservations on this
    // gate. Keep the idle reservation through shutdown so new work cannot race it.
    gate.try_idle()
}

#[cfg(unix)]
pub(super) fn parent_pid() -> Option<u32> {
    let ppid = jcode_sys::getppid();
    (ppid > 0).then_some(ppid as u32)
}

#[cfg(not(unix))]
pub(super) fn parent_pid() -> Option<u32> {
    None
}

#[cfg(unix)]
pub(crate) fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    jcode_sys::pid_exists(pid as i32)
}

/// Owner liveness on non-Unix hosts.
///
/// This used to return `true` unconditionally, which was harmless only while
/// nothing depended on it. Now that a headless `run` owns a temporary server
/// through `--owner-pid`, an always-alive answer means the owner's exit is
/// never noticed on Windows and the server lingers until the idle timeout
/// (30 minutes by default, and the timer does not even start while workers are
/// alive). Delegate to the real check the registry already uses.
///
/// Note the asymmetry with the Unix arm above: that one treats `EPERM` as
/// alive, whereas `is_process_running` reports a process it cannot open as
/// gone. For an owner we spawned ourselves, under the same user, the query
/// right is available; and erring toward "gone" only retires a temporary
/// server early, which is the safe direction for one that is supposed to be
/// ephemeral.
#[cfg(not(unix))]
pub(crate) fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }

    crate::platform::is_process_running(pid)
}
