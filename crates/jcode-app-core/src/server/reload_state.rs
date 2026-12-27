// Purpose: Publish reload marker phases and correlate daemon requests and acknowledgements.
// Invariants: Apply socket ownership policy to foreign markers and match acknowledgement by request ID.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/reload_state_tests.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/server/socket_endpoint.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_policy_tests.rs
// ├── crates/jcode-app-core/src/server/client_event_control.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/reload_marker_scope_tests.rs
// ├── crates/jcode-app-core/src/server/reload_state_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade_tests.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// ├── crates/jcode-app-core/src/server/socket_handoff_tests.rs
// ├── crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-app-core/src/server/window_closure_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests/builds.rs
// └── crates/jcode-app-core/src/tool/selfdev/tests/session_actions.rs
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

#[path = "reload_handoff.rs"]
mod handoff;
pub use handoff::{
    ReloadWaitStatus, await_reload_handoff, inspect_reload_wait_status, reload_process_alive,
    wait_for_reload_handoff_event,
};
pub fn reload_marker_path() -> PathBuf {
    crate::storage::runtime_dir().join("jcode.reload")
}

pub fn write_reload_marker() {
    ReloadState {
        request_id: "unknown".to_string(),
        hash: "unknown".to_string(),
        phase: ReloadPhase::Starting,
        pid: std::process::id(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail: None,
    }
    .write();
}

pub fn clear_reload_marker() {
    let _ = std::fs::remove_file(reload_marker_path());
}

/// Whether a server may delete a reload marker another process owns.
///
/// `jcode.reload` is one file per runtime dir, shared by every socket, but a
/// reload belongs to the process that started it. The split is by *owner*, not
/// by socket: advancing or clearing our own marker is always legitimate, while
/// deleting a marker another live process wrote erases its in-flight
/// `Starting` state and drops the guard that makes clients wait out its drain.
///
/// Guarding at the call site instead, skipping the marker calls wholesale for
/// custom sockets, also suppressed a custom server's own socket-ready
/// publish, stranding its marker in `Starting` after a reload and making it
/// reject messages until the marker expired (review of #1768).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ForeignMarkerPolicy {
    /// The shared daemon owns the runtime-dir marker and cleans up after
    /// stale predecessors.
    MayClear,
    /// A custom-socket server shares the file but not the ownership.
    Preserve,
}

impl ForeignMarkerPolicy {
    fn preserves(self, state_pid: u32, current_pid: u32) -> bool {
        self == Self::Preserve && state_pid != current_pid
    }
}

/// How this server treats a reload marker written by another process.
///
/// `jcode.reload` is one file per runtime dir, shared by every socket. Since
/// the daemon lock became socket-scoped, a server on a custom socket can start
/// while the shared daemon is mid-reload, and both marker call sites below
/// treat a pid mismatch as "stale" and delete it, erasing that daemon's
/// in-flight `Starting` state and dropping the guard that makes clients wait
/// while it drains, so they would send work into a daemon about to interrupt
/// it.
///
/// Two production call sites consult this, and missing either leaves the hole
/// open:
///
/// - `clear_reload_marker_if_stale_for_pid` during bind;
/// - `publish_reload_socket_ready` once the accept loops are live, whose
///   `state.pid != current_pid` branch also clears.
///
/// Note what is *not* restricted: a custom-socket server still reloads itself
/// (`await_reload_signal` runs on every server), and on Unix the exec keeps
/// the same pid, so it must still advance its own marker to `SocketReady`.
/// Suppressing the publish outright left that marker stuck in `Starting` and
/// the server rejecting messages until it expired. The policy is therefore by
/// marker owner, not by socket.
pub(super) fn reload_marker_policy(socket_path: &std::path::Path) -> ForeignMarkerPolicy {
    if super::socket::is_shared_socket(socket_path) {
        ForeignMarkerPolicy::MayClear
    } else {
        ForeignMarkerPolicy::Preserve
    }
}

pub(super) fn clear_reload_marker_if_stale_for_pid(current_pid: u32, policy: ForeignMarkerPolicy) {
    if let Some(state) = ReloadState::load() {
        if state.phase == ReloadPhase::Starting && state.pid == current_pid {
            return;
        }
        if policy.preserves(state.pid, current_pid) {
            return;
        }
        clear_reload_marker();
    }
}

pub fn reload_marker_exists() -> bool {
    reload_marker_path().exists()
}

pub fn reload_marker_active(max_age: Duration) -> bool {
    matches!(
        recent_reload_state(max_age),
        Some(state)
            if matches!(state.phase, ReloadPhase::Starting | ReloadPhase::SocketReady)
    )
}

pub fn recent_reload_state(max_age: Duration) -> Option<ReloadState> {
    let path = reload_marker_path();
    let state = ReloadState::load()?;
    let Ok(metadata) = std::fs::metadata(&path) else {
        return None;
    };
    let Ok(modified) = metadata.modified() else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    let Ok(elapsed) = modified.elapsed() else {
        return Some(state);
    };
    if elapsed <= max_age {
        Some(state)
    } else {
        let _ = std::fs::remove_file(&path);
        None
    }
}

pub fn write_reload_state(
    request_id: &str,
    hash: &str,
    phase: ReloadPhase,
    detail: Option<String>,
) {
    ReloadState {
        request_id: request_id.to_string(),
        hash: hash.to_string(),
        phase,
        pid: std::process::id(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        detail,
    }
    .write();
}

pub(super) fn publish_reload_socket_ready(policy: ForeignMarkerPolicy) {
    let Some(state) = ReloadState::load() else {
        crate::logging::warn(
            "Server reached socket-ready publish point, but no reload marker was present",
        );
        return;
    };

    let current_pid = std::process::id();
    if state.phase == ReloadPhase::Starting && state.pid == current_pid {
        super::reload_trace::record_value(
            &state.request_id,
            "socket_ready",
            serde_json::json!({
                "hash": &state.hash,
                "detail": &state.detail,
            }),
        );
        write_reload_state(
            &state.request_id,
            &state.hash,
            ReloadPhase::SocketReady,
            state.detail.clone(),
        );
        crate::logging::info(&format!(
            "Published reload socket-ready state for request {}",
            state.request_id
        ));
    } else if state.phase != ReloadPhase::Starting {
        crate::logging::warn(&format!(
            "Server reached socket-ready publish point, but reload marker phase was {:?} (pid={}, current_pid={})",
            state.phase, state.pid, current_pid
        ));
    } else if state.pid != current_pid {
        if policy.preserves(state.pid, current_pid) {
            crate::logging::warn(&format!(
                "Server reached socket-ready publish point, but reload marker pid {} did not match current pid {}; leaving it to its owner",
                state.pid, current_pid
            ));
            return;
        }
        crate::logging::warn(&format!(
            "Server reached socket-ready publish point, but reload marker pid {} did not match current pid {}; clearing stale marker",
            state.pid, current_pid
        ));
        clear_reload_marker();
    }
}

#[derive(Clone, Debug)]
pub struct ReloadSignal {
    pub hash: String,
    pub triggering_session: Option<String>,
    pub prefer_selfdev_binary: bool,
    pub request_id: String,
}

#[derive(Clone, Debug)]
pub struct ReloadAck {
    pub hash: String,
    pub request_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReloadPhase {
    Starting,
    SocketReady,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReloadState {
    pub request_id: String,
    pub hash: String,
    pub phase: ReloadPhase,
    pub pid: u32,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ReloadState {
    fn path() -> PathBuf {
        reload_marker_path()
    }

    pub(crate) fn write(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = crate::storage::ensure_dir(parent);
        }
        let _ = crate::storage::write_json(&path, self);
    }

    pub fn load() -> Option<Self> {
        let path = Self::path();
        if !path.exists() {
            return None;
        }
        crate::storage::read_json(&path).ok()
    }
}

pub fn reload_state_summary(max_age: Duration) -> String {
    match recent_reload_state(max_age) {
        Some(state) => format!(
            "request={} hash={} phase={:?} pid={} detail={}",
            state.request_id,
            state.hash,
            state.phase,
            state.pid,
            state.detail.unwrap_or_else(|| "<none>".to_string())
        ),
        None => "no recent reload state".to_string(),
    }
}

type ReloadSignalChannel = (
    tokio::sync::watch::Sender<Option<ReloadSignal>>,
    tokio::sync::watch::Receiver<Option<ReloadSignal>>,
);

type ReloadAckChannel = (
    tokio::sync::watch::Sender<Option<ReloadAck>>,
    tokio::sync::watch::Receiver<Option<ReloadAck>>,
);

/// Global reload signal channel. The selfdev tool and debug commands fire this;
/// the server awaits it instead of polling the filesystem.
static RELOAD_SIGNAL: std::sync::OnceLock<ReloadSignalChannel> = std::sync::OnceLock::new();

static RELOAD_ACK: std::sync::OnceLock<ReloadAckChannel> = std::sync::OnceLock::new();

pub(super) fn reload_signal() -> &'static ReloadSignalChannel {
    RELOAD_SIGNAL.get_or_init(|| tokio::sync::watch::channel(None))
}

#[cfg(test)]
pub(crate) fn subscribe_reload_signal_for_tests()
-> tokio::sync::watch::Receiver<Option<ReloadSignal>> {
    reload_signal().1.clone()
}

pub(super) fn reload_ack() -> &'static ReloadAckChannel {
    RELOAD_ACK.get_or_init(|| tokio::sync::watch::channel(None))
}

/// Send a reload signal to the server (called by selfdev tool / debug commands).
pub fn send_reload_signal(
    hash: String,
    triggering_session: Option<String>,
    prefer_selfdev_binary: bool,
) -> String {
    let request_id = crate::id::new_id("reload");
    crate::logging::info(&format!(
        "send_reload_signal: request={} hash={} triggering_session={:?} prefer_selfdev_binary={} current_pid={}",
        request_id,
        hash,
        triggering_session,
        prefer_selfdev_binary,
        std::process::id()
    ));
    let (tx, _) = reload_signal();
    let _ = tx.send(Some(ReloadSignal {
        hash,
        triggering_session,
        prefer_selfdev_binary,
        request_id: request_id.clone(),
    }));
    request_id
}

pub fn acknowledge_reload_signal(signal: &ReloadSignal) {
    crate::logging::info(&format!(
        "acknowledge_reload_signal: request={} hash={} triggering_session={:?} prefer_selfdev_binary={}",
        signal.request_id, signal.hash, signal.triggering_session, signal.prefer_selfdev_binary
    ));
    let (tx, _) = reload_ack();
    let _ = tx.send(Some(ReloadAck {
        hash: signal.hash.clone(),
        request_id: signal.request_id.clone(),
    }));
}

/// Why the server refused this request, if it did. It is written before the
/// request is acknowledged.
pub fn reload_refusal(request_id: &str) -> Option<String> {
    ReloadState::load()
        .filter(|state| state.phase == ReloadPhase::Failed && state.request_id == request_id)
        .map(|state| {
            state
                .detail
                .unwrap_or_else(|| "unknown reload failure".to_string())
        })
}

pub async fn wait_for_reload_ack(
    request_id: &str,
    timeout: std::time::Duration,
) -> anyhow::Result<ReloadAck> {
    let mut rx = reload_ack().1.clone();
    let started = std::time::Instant::now();
    crate::logging::info(&format!(
        "wait_for_reload_ack: waiting request={} timeout_ms={}",
        request_id,
        timeout.as_millis()
    ));

    if let Some(ack) = rx.borrow_and_update().clone()
        && ack.request_id == request_id
    {
        crate::logging::info(&format!(
            "wait_for_reload_ack: immediate ack request={} after {}ms",
            request_id,
            started.elapsed().as_millis()
        ));
        return Ok(ack);
    }

    let request_id = request_id.to_string();
    tokio::time::timeout(timeout, async move {
        loop {
            rx.changed()
                .await
                .map_err(|_| anyhow::anyhow!("reload acknowledgement channel closed"))?;
            if let Some(ack) = rx.borrow_and_update().clone()
                && ack.request_id == request_id
            {
                crate::logging::info(&format!(
                    "wait_for_reload_ack: received ack request={} after {}ms",
                    request_id,
                    started.elapsed().as_millis()
                ));
                return Ok(ack);
            }
        }
    })
    .await
    .map_err(|_| {
        anyhow::anyhow!(
            "timed out waiting for reload acknowledgement after {}ms (state={})",
            started.elapsed().as_millis(),
            reload_state_summary(Duration::from_secs(60))
        )
    })?
}

#[cfg(test)]
#[path = "reload_state_tests.rs"]
mod tests;
