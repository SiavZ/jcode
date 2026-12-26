// Purpose: Resolve debug access, idle thresholds, shared MCP state, swarm identity and binary update availability.
// Invariants: Group worktrees by common repository directory and advertise updates only for provably newer payloads.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server/deleted_suffix_tests.rs
// ├── crates/jcode-app-core/src/server/newer_binary_tests.rs
// ├── crates/jcode-app-core/src/server/newest_reload_candidate_integration_tests.rs
// ├── crates/jcode-app-core/src/server/pick_newest_candidate_tests.rs
// ├── crates/jcode-app-core/src/server/reload_exec_target.rs
// ├── crates/jcode-app-core/src/server/reload_target_tests.rs
// ├── crates/jcode-app-core/src/server/running_server_binary_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [runtime]
// ├── external: tempfile [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_rename.rs
// ├── crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/commands.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/newer_binary_tests.rs
// ├── crates/jcode-app-core/src/server/newest_reload_candidate_integration_tests.rs
// ├── crates/jcode-app-core/src/server/running_server_binary_tests.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_memory_sampling.rs
// ├── crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// └── crates/jcode-app-core/src/server/worker_revive.rs
use crate::build;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::OnceCell;

/// Default embedding idle unload threshold. The local MiniLM runtime adds about
/// 150 MiB of resident memory after its first query, while loading it takes only
/// about 200 ms and memory retrieval runs off the interactive turn path. Keep it
/// warm for short bursts, but do not pin it through long quiet periods.
const EMBEDDING_IDLE_UNLOAD_DEFAULT_SECS: u64 = 60;

pub(crate) fn debug_control_allowed() -> bool {
    // Check config file setting
    if crate::config::config().display.debug_socket {
        return true;
    }
    if jcode_env::var("JCODE_DEBUG_CONTROL")
        .ok()
        .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
    {
        return true;
    }
    // Check for file-based toggle (allows enabling without restart)
    if let Ok(jcode_dir) = crate::storage::jcode_dir()
        && jcode_dir.join("debug_control").exists()
    {
        return true;
    }
    false
}

pub(crate) fn embedding_idle_unload_secs() -> u64 {
    parse_embedding_idle_unload_secs(
        jcode_env::var("JCODE_EMBEDDING_IDLE_UNLOAD_SECS")
            .ok()
            .as_deref(),
    )
}

fn parse_embedding_idle_unload_secs(value: Option<&str>) -> u64 {
    value
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(EMBEDDING_IDLE_UNLOAD_DEFAULT_SECS)
}

#[cfg(test)]
mod embedding_idle_tests {
    use super::*;

    #[test]
    fn idle_unload_defaults_to_one_minute_and_accepts_positive_override() {
        assert_eq!(parse_embedding_idle_unload_secs(None), 60);
        assert_eq!(parse_embedding_idle_unload_secs(Some("15")), 15);
        assert_eq!(parse_embedding_idle_unload_secs(Some("0")), 60);
        assert_eq!(parse_embedding_idle_unload_secs(Some("invalid")), 60);
    }
}

pub(crate) async fn get_shared_mcp_pool(
    cell: &OnceCell<Arc<crate::mcp::SharedMcpPool>>,
) -> Arc<crate::mcp::SharedMcpPool> {
    cell.get_or_init(|| async { Arc::new(crate::mcp::SharedMcpPool::from_default_config()) })
        .await
        .clone()
}

#[path = "reload_exec_target.rs"]
mod reload_exec_target;
pub use reload_exec_target::MANAGED_CLOUD_LIVE_RELOAD_MARKER;
#[cfg(test)]
use reload_exec_target::{
    ReloadTargetDecision, guarded_reload_target, newest_reload_candidate, pick_newest_candidate,
    strip_deleted_suffix,
};
#[cfg(all(test, unix))]
use reload_exec_target::{managed_cloud_reload_target_in, pin_launch_path, resolve_launch_path};
pub(crate) use reload_exec_target::{
    running_server_binary, server_update_candidate, startable_reload_target,
};
fn canonicalize_or(path: PathBuf) -> PathBuf {
    std::fs::canonicalize(&path).unwrap_or(path)
}

#[cfg(all(test, unix))]
mod managed_cloud_target_tests {
    use super::managed_cloud_reload_target_in;

    #[test]
    fn managed_daemon_reloads_onto_the_selected_release_even_if_older() {
        let dir = tempfile::tempdir().unwrap();
        let releases = dir.path().join("releases");
        let old = releases.join("aaa/jcode-linux-x86_64");
        let new = releases.join("bbb/jcode-linux-x86_64");
        for binary in [&old, &new] {
            std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
            std::fs::write(binary, b"bin").unwrap();
        }
        let launcher = dir.path().join("jcode");
        std::os::unix::fs::symlink(&new, &launcher).unwrap();
        let prefix = format!("{}/", std::fs::canonicalize(&releases).unwrap().display());
        let running = std::fs::canonicalize(&old).unwrap();
        let (target, label) =
            managed_cloud_reload_target_in(Some(&running), &launcher, &prefix).unwrap();
        assert_eq!(target, std::fs::canonicalize(&new).unwrap());
        assert_eq!(label, "managed-cloud");
        // Repointing to an older pinned release is still followed.
        std::fs::remove_file(&launcher).unwrap();
        std::os::unix::fs::symlink(&old, &launcher).unwrap();
        let (target, _) =
            managed_cloud_reload_target_in(Some(&running), &launcher, &prefix).unwrap();
        assert_eq!(target, running);
    }

    #[test]
    fn unmanaged_daemons_keep_channel_selection() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join("jcode");
        std::fs::write(&launcher, b"bin").unwrap();
        let local = dir.path().join("builds/versions/x/jcode");
        assert!(
            managed_cloud_reload_target_in(Some(&local), &launcher, "/opt/jcode-cloud/releases/")
                .is_none()
        );
        assert!(
            managed_cloud_reload_target_in(None, &launcher, "/opt/jcode-cloud/releases/").is_none()
        );
    }
}

#[cfg(all(test, unix))]
#[path = "running_server_binary_tests.rs"]
mod running_server_binary_tests;

pub(crate) fn git_common_dir_for(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(dir) = current {
        let dotgit = dir.join(".git");
        if dotgit.is_dir() {
            return Some(canonicalize_or(dotgit));
        }
        if dotgit.is_file() {
            let content = std::fs::read_to_string(&dotgit).ok()?;
            let gitdir_line = content
                .lines()
                .find(|line| line.trim_start().starts_with("gitdir:"))?;
            let raw = gitdir_line
                .trim_start()
                .trim_start_matches("gitdir:")
                .trim();
            if raw.is_empty() {
                return None;
            }
            let gitdir = if Path::new(raw).is_absolute() {
                PathBuf::from(raw)
            } else {
                dir.join(raw)
            };
            let gitdir = canonicalize_or(gitdir);
            // Worktree gitdir looks like: <repo>/.git/worktrees/<name>
            if let Some(parent) = gitdir.parent()
                && parent.file_name().and_then(|s| s.to_str()) == Some("worktrees")
                && let Some(common) = parent.parent()
            {
                return Some(canonicalize_or(common.to_path_buf()));
            }
            return Some(gitdir);
        }
        current = dir.parent();
    }
    None
}

pub(crate) fn swarm_id_for_dir(dir: Option<PathBuf>) -> Option<String> {
    if let Ok(sw_id) = jcode_env::var("JCODE_SWARM_ID") {
        let trimmed = sw_id.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let dir = dir?;
    if let Some(git_common) = git_common_dir_for(&dir) {
        return Some(git_common.to_string_lossy().to_string());
    }
    Some(dir.to_string_lossy().to_string())
}

/// Return the swarm identity for an independently-created root session.
///
/// Swarm plans are keyed by swarm id. Deriving that id from the working
/// directory made every session opened in one repository share one plan, even
/// when those sessions were unrelated. Root sessions therefore own a swarm by
/// default. `JCODE_SWARM_ID` remains an explicit opt-in to a shared swarm.
pub(crate) fn swarm_id_for_session(session_id: &str) -> Option<String> {
    if let Ok(sw_id) = jcode_env::var("JCODE_SWARM_ID") {
        let trimmed = sw_id.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    default_swarm_id_for_session(session_id)
}

pub(super) fn default_swarm_id_for_session(session_id: &str) -> Option<String> {
    if session_id.trim().is_empty() {
        None
    } else {
        Some(format!("session:{session_id}"))
    }
}

#[cfg(test)]
mod swarm_identity_tests {
    use super::default_swarm_id_for_session;

    #[test]
    fn independent_root_sessions_have_distinct_swarm_ids() {
        assert_eq!(
            default_swarm_id_for_session("session-one").as_deref(),
            Some("session:session-one")
        );
        assert_eq!(
            default_swarm_id_for_session("session-two").as_deref(),
            Some("session:session-two")
        );
        assert_ne!(
            default_swarm_id_for_session("session-one"),
            default_swarm_id_for_session("session-two")
        );
    }

    #[test]
    fn empty_session_cannot_own_a_swarm() {
        assert_eq!(default_swarm_id_for_session("  "), None);
    }
}

/// Decide whether any reload candidate is *provably* newer than the running
/// server binary.
///
/// This is intentionally conservative. An earlier version reported "update
/// available" whenever the mtime comparison was inconclusive (e.g. a metadata
/// read failed) as long as the candidate path differed from the running exe.
/// On some systems that fallback fired permanently, so the client would
/// auto-reload the server, the server would exec into the candidate, and the
/// freshly-exec'd server would again report an update -> an infinite reload
/// loop that flickers the terminal (see issue #277).
///
/// We now only report an update when we can read both mtimes and the candidate
/// is strictly newer than the running binary. Any uncertainty suppresses the
/// auto-reload signal so it can never wedge the client into a loop.
fn newer_binary_available(
    current_mtime: Option<std::time::SystemTime>,
    current_canonical: Option<&Path>,
    candidates: impl IntoIterator<Item = (PathBuf, Option<std::time::SystemTime>)>,
) -> bool {
    let Some(current_time) = current_mtime else {
        crate::logging::warn(
            "server_has_newer_binary: current executable mtime unavailable; suppressing auto-reload update signal",
        );
        return false;
    };

    candidates.into_iter().any(|(candidate, candidate_mtime)| {
        // Reloading into ourselves is never an "update".
        if current_canonical == Some(candidate.as_path()) {
            return false;
        }

        match candidate_mtime {
            Some(candidate_time) => candidate_time > current_time,
            None => {
                crate::logging::warn(&format!(
                    "server_has_newer_binary: candidate mtime unavailable for {}; suppressing auto-reload update signal",
                    candidate.display()
                ));
                false
            }
        }
    })
}

pub(crate) fn server_has_newer_binary() -> bool {
    // Directional check only: report an update solely when a reload *candidate*
    // binary is strictly newer than the binary we are running.
    //
    // We deliberately do NOT treat "my version differs from the installed
    // channel markers" as "I am outdated". That conflated *different* with
    // *older* and caused a real regression (issue #291): a newer self-dev /
    // shared-server daemon (e.g. v0.17.23-dev) running alongside an older
    // release client would be told to "reload" and downgrade itself, because
    // its git hash no longer matched the `current`/`stable` channel markers
    // after a release build moved them. It also fed the reload-loop family from
    // issue #277, since a server that merely "differs" can never make the
    // difference go away by reloading.
    //
    // `UPDATE_SEMVER` is the base Cargo version for every dev build, so it
    // cannot order two dev builds; binary mtime is the only robust, directional
    // signal we have. `newer_binary_available` compares candidate mtimes against
    // the running binary, excludes reloading into ourselves, and treats any
    // uncertainty (unreadable mtime) as "no update".
    //
    // Strip the Linux " (deleted)" marker (see `strip_deleted_suffix`) so an
    // in-place rebuild does not make the running binary's mtime unreadable and
    // suppress a legitimate update signal.
    //
    // All paths are resolved through `build::resolve_binary_payload` so release
    // installs (channel symlink -> wrapper script -> `.bin` payload) compare the
    // payload that actually runs. Comparing the wrapper script against the
    // running payload compared two different files with unrelated mtimes, which
    // could report a phantom update forever and wedge clients into an infinite
    // reload loop right after `/update`.
    let current_exe = running_server_binary();
    let current_canonical = current_exe
        .as_ref()
        .map(|path| build::resolve_binary_payload(path));
    let current_mtime = current_canonical
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok());

    let mut candidates = HashSet::new();
    for is_selfdev_session in [false, true] {
        if let Some((candidate, _label)) = server_update_candidate(is_selfdev_session) {
            candidates.insert(build::resolve_binary_payload(&candidate));
        }
    }

    let candidates_with_mtimes = candidates.into_iter().map(|candidate| {
        let candidate_mtime = std::fs::metadata(&candidate)
            .ok()
            .and_then(|m| m.modified().ok());
        (candidate, candidate_mtime)
    });

    newer_binary_available(
        current_mtime,
        current_canonical.as_deref(),
        candidates_with_mtimes,
    )
}

/// Server identity for multi-server support
#[derive(Debug, Clone)]
pub struct ServerIdentity {
    /// Full server ID (e.g., "server_blazing_1705012345678")
    pub id: String,
    /// Short name (e.g., "blazing")
    pub name: String,
    /// Icon for display (e.g., "🔥")
    pub icon: String,
    /// Git hash of the binary
    pub git_hash: String,
    /// Version string (e.g., "v0.1.123")
    pub version: String,
}

impl ServerIdentity {
    /// Display name with icon (e.g., "🔥 blazing")
    pub fn display_name(&self) -> String {
        format!("{} {}", self.icon, self.name)
    }
}

pub(crate) fn startup_headless_recovery_test_delay() -> Option<std::time::Duration> {
    let raw = jcode_env::var("JCODE_TEST_HEADLESS_STARTUP_RECOVERY_DELAY_MS").ok()?;
    let delay_ms = raw.trim().parse::<u64>().ok()?;
    (delay_ms > 0).then(|| std::time::Duration::from_millis(delay_ms))
}

#[cfg(test)]
#[path = "deleted_suffix_tests.rs"]
mod deleted_suffix_tests;
#[cfg(test)]
#[path = "newer_binary_tests.rs"]
mod newer_binary_tests;
#[cfg(test)]
#[path = "newest_reload_candidate_integration_tests.rs"]
mod newest_reload_candidate_integration_tests;
#[cfg(test)]
#[path = "pick_newest_candidate_tests.rs"]
mod pick_newest_candidate_tests;
#[cfg(test)]
#[path = "reload_target_tests.rs"]
mod reload_target_tests;
