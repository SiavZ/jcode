// Purpose: Select private sockets, recover explicit temporary policy across exec and retire idle servers.
// Invariants: Validate owner metadata against the socket and hold the idle reservation through save draining and cleanup.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/lifecycle/shutdown.rs
// ├── crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/lifecycle/tests.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// └── crates/jcode-app-core/src/server/runtime_upgrade.rs
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

mod shutdown;
#[cfg(test)]
use shutdown::has_pending_session_work;
pub(crate) use shutdown::process_alive;
use shutdown::{
    parent_pid, pending_session_work, reserve_temporary_shutdown, temporary_shutdown_due,
};

const TEMP_SERVER_ENV: &str = "JCODE_TEMP_SERVER";
const SERVER_SCOPE_ENV: &str = "JCODE_SERVER_SCOPE";
const OWNER_PID_ENV: &str = "JCODE_SERVER_OWNER_PID";
// Client-side provenance only. Never enable the daemon's temporary policy
// just because a subprocess inherited this marker.
const RUN_OWNER_ENV: &str = "JCODE_PER_RUN_SERVER_OWNER_PID";
const TEMP_IDLE_SECS_ENV: &str = "JCODE_TEMP_SERVER_IDLE_SECS";
const DEFAULT_TEMP_IDLE_SECS: u64 = 30 * 60;
const TEMP_SERVER_EXIT_CODE: i32 = super::EXIT_IDLE_TIMEOUT;

/// Wait (bounded) for an in-flight session save before the process exits.
/// Exiting between a checkpoint's snapshot write and journal delete used to
/// duplicate history on the next load (#1632).
pub(crate) async fn drain_session_saves_before_exit() {
    crate::logging::info("Server shutting down gracefully, draining session saves");
    let drained = tokio::task::spawn_blocking(|| {
        crate::session::drain_saves_for_shutdown(Duration::from_secs(5))
    })
    .await
    .unwrap_or(false);
    if !drained {
        crate::logging::warn("Shutdown: a session save was still running after 5s; exiting anyway");
    }
}

/// SIGTERM: let in-flight session saves finish, record the attached turns the
/// exit cuts so their clients continue once, exit. Nothing is stopped or
/// started here.
#[cfg(unix)]
pub(crate) async fn exit_on_sigterm(
    members: Arc<RwLock<std::collections::HashMap<String, super::SwarmMember>>>,
    relays_turns: bool,
) -> ! {
    drain_session_saves_before_exit().await;
    // The save gate stays closed from here on and turns park on it, so this
    // must not wait on the runtime again. A hosted daemon only relays turns.
    if !relays_turns {
        let (done, finished) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let recorded = super::reload_recovery::shutdown::persist_shutdown_intents(
                members.blocking_read().values(),
            );
            crate::logging::info(&format!(
                "Shutdown: recorded {recorded} interrupted attached turn(s) for recovery"
            ));
            drop(done);
        });
        // A hung disk or a parked lock holder must not hold the exit.
        let waited = super::run_blocking_io(|| finished.recv_timeout(Duration::from_secs(2)));
        if waited == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            crate::logging::warn("Shutdown: recovery intents not recorded in time");
        }
    }
    std::process::exit(0);
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TemporaryServerPolicy {
    pub(crate) owner_pid: Option<u32>,
    pub(crate) idle_timeout_secs: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct TemporaryServerMetadata {
    schema_version: u32,
    scope: String,
    pid: u32,
    ppid: Option<u32>,
    owner_pid: Option<u32>,
    started_at: String,
    socket_path: String,
    debug_socket_path: String,
    idle_timeout_secs: u64,
    argv: Vec<String>,
}

fn per_run_socket(owner: u32) -> String {
    format!("/tmp/jcode-serverless-{owner}.sock")
}

fn matches_run_owner(socket: &Path, owner: u32) -> bool {
    owner > 0
        && (socket == Path::new(&per_run_socket(owner))
            || socket
                .to_str()
                .and_then(|path| path.strip_prefix(&format!("/tmp/jcode-local-{owner}-")))
                .and_then(|name| name.strip_suffix(".sock"))
                .is_some_and(|nonce| {
                    nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit())
                }))
}

/// Remember the socket independently of the grant: offline fallback and a
/// subsequent `--no-serverless` client exec still own this same private path.
pub fn use_per_run_socket() -> String {
    let owner = std::process::id();
    let socket = per_run_socket(owner);
    crate::env::set_var(RUN_OWNER_ENV, owner.to_string());
    super::set_socket_path(&socket);
    socket
}

/// F2 re-execs on the same PID on Unix. Reusing the per-PID socket would
/// reconnect to the relay, and a shared daemon may have cached an older copy
/// of this conversation. Start a fresh local agent from the saved journal.
pub fn use_local_resume_socket() {
    let owner = std::process::id();
    let nonce = uuid::Uuid::new_v4().simple();
    crate::env::set_var(RUN_OWNER_ENV, owner.to_string());
    super::set_socket_path(&format!("/tmp/jcode-local-{owner}-{nonce}.sock"));
}

/// A secondary TUI can win the spawn lock after a crash. It may have received
/// only JCODE_SOCKET, so recover the original owner from the previous daemon's
/// sidecar. A socket name or an inherited serverless grant alone proves nothing.
pub fn per_run_server_owner(socket: &Path) -> Option<u32> {
    if let Ok(value) = jcode_env::var(RUN_OWNER_ENV)
        && let Ok(owner) = value.parse::<u32>()
        && matches_run_owner(socket, owner)
    {
        return Some(owner);
    }
    if super::is_shared_socket(socket) {
        return None;
    }
    recorded_run_policy(socket, &metadata_path(socket)).and_then(|policy| policy.owner_pid)
}

fn recorded_run_policy(socket: &Path, path: &Path) -> Option<TemporaryServerPolicy> {
    match read_run_policy(socket, path) {
        Ok(policy) => policy,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot read server ownership for {}: {error}",
                socket.display()
            ));
            None
        }
    }
}

fn read_run_policy(socket: &Path, path: &Path) -> std::io::Result<Option<TemporaryServerPolicy>> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let info = file.metadata()?;
    if !info.is_file() || info.len() > 64 * 1024 {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if info.uid() != jcode_sys::geteuid() || info.mode() & 0o022 != 0 {
            return Ok(None);
        }
    }
    let meta: TemporaryServerMetadata = serde_json::from_reader(file.take(64 * 1024))?;
    if meta.schema_version != 1
        || meta.scope != "temporary"
        || Path::new(&meta.socket_path) != socket
    {
        return Ok(None);
    }
    Ok(meta
        .owner_pid
        .filter(|owner| matches_run_owner(socket, *owner))
        .map(|owner| TemporaryServerPolicy {
            owner_pid: Some(owner),
            idle_timeout_secs: meta.idle_timeout_secs,
        }))
}

/// Legacy binaries exec `serve --socket` without forwarding the private
/// lifetime. Concurrent reloads overwrite the one runtime-wide marker, but
/// ordinary reloads also pass a process-local startup hint. Check its presence
/// before provider initialization consumes it. Neither hint establishes an
/// owner: only a validated sidecar for this exact private socket can do that.
pub fn restore_legacy_server_lifetime(socket: &Path) -> bool {
    if temporary_server_enabled() {
        return true;
    }
    if super::is_shared_socket(socket) {
        return false;
    }
    let reloading = jcode_env::var_os("JCODE_RELOAD_AUTH_STATUS").is_some();
    let marker = super::ReloadState::load();
    let Some(policy) =
        legacy_exec_policy(socket, &metadata_path(socket), reloading, marker.as_ref())
    else {
        return false;
    };
    configure_temporary_server(policy.owner_pid, Some(policy.idle_timeout_secs));
    true
}

fn legacy_exec_policy(
    socket: &Path,
    path: &Path,
    reloading: bool,
    marker: Option<&super::ReloadState>,
) -> Option<TemporaryServerPolicy> {
    if reloading {
        return recorded_run_policy(socket, path);
    }
    let marker = marker?;
    if marker.pid != std::process::id() || marker.phase != super::ReloadPhase::Starting {
        return None;
    }
    let Ok(started) = marker.timestamp.parse::<chrono::DateTime<chrono::Utc>>() else {
        return None;
    };
    if !(chrono::Duration::zero()..=chrono::Duration::seconds(60))
        .contains(&(chrono::Utc::now() - started))
    {
        return None;
    }
    recorded_run_policy(socket, path)
}

/// Keep the original owner and timeout explicit across both reload and
/// packaged upgrades, rather than relying on exec inheriting the env overlay.
pub(super) fn append_reexec_serve_args(cmd: &mut std::process::Command, socket: &Path) {
    cmd.arg("serve").arg("--socket").arg(socket);
    if let Some(policy) = temporary_server_policy_from_env() {
        cmd.arg("--temporary-server");
        if let Some(owner) = policy.owner_pid {
            cmd.arg("--owner-pid").arg(owner.to_string());
        }
        cmd.arg("--temp-idle-timeout-secs")
            .arg(policy.idle_timeout_secs.to_string());
    }
}

pub fn configure_temporary_server(owner_pid: Option<u32>, idle_timeout_secs: Option<u64>) {
    crate::env::set_var(TEMP_SERVER_ENV, "1");
    crate::env::set_var(SERVER_SCOPE_ENV, "temporary");
    if let Some(owner_pid) = owner_pid {
        crate::env::set_var(OWNER_PID_ENV, owner_pid.to_string());
    }
    if let Some(idle_timeout_secs) = idle_timeout_secs {
        crate::env::set_var(TEMP_IDLE_SECS_ENV, idle_timeout_secs.to_string());
    }
}

pub(crate) fn temporary_server_policy_from_env() -> Option<TemporaryServerPolicy> {
    if !temporary_server_enabled() {
        return None;
    }
    let owner_pid = jcode_env::var(OWNER_PID_ENV)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|pid| *pid > 0);
    let idle_timeout_secs = jcode_env::var(TEMP_IDLE_SECS_ENV)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_TEMP_IDLE_SECS);

    Some(TemporaryServerPolicy {
        owner_pid,
        idle_timeout_secs,
    })
}

/// True for explicit daemon lifetime markers, not a client grant or socket name.
pub fn temporary_server_enabled() -> bool {
    env_truthy(TEMP_SERVER_ENV)
        || jcode_env::var(SERVER_SCOPE_ENV)
            .ok()
            .map(|value| value.eq_ignore_ascii_case("temporary"))
            .unwrap_or(false)
}

fn env_truthy(name: &str) -> bool {
    jcode_env::var(name)
        .ok()
        .map(|value| matches!(value.as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

pub(crate) fn metadata_path(socket_path: &Path) -> PathBuf {
    let filename = socket_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("jcode.sock");
    socket_path.with_file_name(format!("{filename}.server.json"))
}

pub(crate) fn write_temporary_metadata(
    socket_path: &Path,
    debug_socket_path: &Path,
    policy: &TemporaryServerPolicy,
) -> Option<PathBuf> {
    let path = metadata_path(socket_path);
    let metadata = TemporaryServerMetadata {
        schema_version: 1,
        scope: "temporary".to_string(),
        pid: std::process::id(),
        ppid: parent_pid(),
        owner_pid: policy.owner_pid,
        started_at: chrono::Utc::now().to_rfc3339(),
        socket_path: socket_path.display().to_string(),
        debug_socket_path: debug_socket_path.display().to_string(),
        idle_timeout_secs: policy.idle_timeout_secs,
        argv: std::env::args().collect(),
    };

    // A crash during reload must leave the previous ownership witness intact,
    // never a truncated record. NamedTempFile also creates private files.
    let publish = || -> std::io::Result<()> {
        let parent = path
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut tmp, &metadata)?;
        tmp.persist(&path)?;
        Ok(())
    };
    match publish() {
        Ok(()) => Some(path),
        Err(error) => {
            crate::logging::warn(&format!(
                "Failed to write temporary server metadata {}: {error}",
                path.display()
            ));
            None
        }
    }
}

pub(crate) fn cleanup_temporary_metadata(socket_path: &Path) {
    let _ = std::fs::remove_file(metadata_path(socket_path));
}

/// A claimed scheduled item is already removed from durable storage, but the
/// turn that will deliver it may not have started yet. Protect that gap too.
pub(crate) async fn reserve_per_run_delivery(
    gate: &crate::runtime_activity::ActivityGate,
) -> Option<crate::runtime_activity::ActivityReservation> {
    let owner = temporary_server_policy_from_env()?.owner_pid?;
    if !matches_run_owner(&super::socket_path(), owner) {
        return None;
    }
    Some(gate.enter_global().await)
}

pub(crate) fn spawn_temporary_lifecycle_monitor(
    client_count: Arc<RwLock<usize>>,
    sessions: super::SessionAgents,
    swarm_state: super::SwarmState,
    socket_path: PathBuf,
    debug_socket_path: PathBuf,
    server_id: String,
    policy: TemporaryServerPolicy,
) {
    tokio::spawn(async move {
        let per_run = policy
            .owner_pid
            .is_some_and(|owner| matches_run_owner(&socket_path, owner));
        let mut idle_since: Option<Instant> = None;
        let mut check_interval = tokio::time::interval(Duration::from_secs(10));
        // The first tick is immediate. Give a secondary client time to attach
        // to a replacement even when the original owner has already gone.
        if per_run {
            check_interval.tick().await;
        }

        loop {
            check_interval.tick().await;

            let owner_gone = policy
                .owner_pid
                .is_some_and(|owner| owner != std::process::id() && !process_alive(owner));
            let count = *client_count.read().await;
            if count != 0 || super::has_live_headless_worker(&sessions, &swarm_state).await {
                idle_since = None;
            } else {
                idle_since.get_or_insert_with(Instant::now);
            }
            let idle = idle_since.map(|since| since.elapsed());
            if !temporary_shutdown_due(per_run, owner_gone, idle, policy.idle_timeout_secs) {
                continue;
            }
            if !per_run {
                shutdown_temporary_server(&server_id, &socket_path, &debug_socket_path).await;
            }
            if pending_session_work(&sessions).await {
                continue;
            }

            // Owner loss skips the idle timeout, never the work checks. Recheck
            // after disk I/O and keep the connection count frozen until exit.
            let clients = client_count.read().await;
            let Some(_idle) = reserve_temporary_shutdown(
                crate::runtime_activity::global(),
                *clients,
                super::has_live_headless_worker(&sessions, &swarm_state).await,
                crate::bus::Bus::global()
                    .runtime_delivery_checkpoint()
                    .is_none(),
            ) else {
                continue;
            };
            crate::logging::info(&format!(
                "Temporary server idle for {}s (owner={:?}, gone={owner_gone}). Shutting down.",
                idle.map_or(0, |elapsed| elapsed.as_secs()),
                policy.owner_pid
            ));
            shutdown_temporary_server(&server_id, &socket_path, &debug_socket_path).await;
        }
    });
}

async fn shutdown_temporary_server(
    server_id: &str,
    socket_path: &Path,
    debug_socket_path: &Path,
) -> ! {
    drain_session_saves_before_exit().await;
    let _ = crate::registry::unregister_server(server_id).await;
    crate::transport::remove_socket(socket_path);
    crate::transport::remove_socket(debug_socket_path);
    cleanup_temporary_metadata(socket_path);
    // `std::process::exit` skips `DaemonLockGuard::drop`, so clear the lock
    // this process holds. Per-run sockets would otherwise leave one stale lock
    // file behind per run.
    #[cfg(unix)]
    super::socket::cleanup_held_daemon_lock();
    // Same for the build-hash sidecar the registry publisher writes next to
    // the socket: an ephemeral server must leave nothing behind.
    let _ = std::fs::remove_file(format!("{}.hash", socket_path.display()));
    std::process::exit(TEMP_SERVER_EXIT_CODE);
}

#[cfg(test)]
mod tests;
