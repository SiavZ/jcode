// Purpose: Track file accesses by path and maintain the reverse session index.
// Invariants: Clear both directions when a session leaves and rebuild the reverse index after expiry.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_target_tests.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_grace_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_response_registry_tests.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/clear.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/concurrency.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/lightweight_member.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// └── crates/jcode-app-core/src/server/session_accounts_tests.rs
//! Service handle that owns the server's file-touch tracking state.
//!
//! Historically the [`Server`](super::Server) struct held two raw
//! `Arc<RwLock<..>>` maps for file-touch tracking and every call site reached
//! directly into them. This service consolidates that state behind
//! intention-revealing methods so the rest of the server no longer needs to
//! know the internal map shapes or locking order.
//!
//! The two indexes are kept in sync:
//! * forward: `path -> chronological accesses`
//! * reverse: `session_id -> set of touched paths`

use super::FileAccess;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Shared ownership of the server's file-touch tracking indexes.
///
/// Cloning is cheap: every clone shares the same underlying `Arc`-backed maps,
/// matching the previous behavior where the raw `Arc<RwLock<..>>` fields were
/// cloned and passed around.
#[derive(Clone)]
pub(crate) struct FileTouchService {
    /// Forward index: path -> list of accesses (chronological order).
    touches: Arc<RwLock<HashMap<PathBuf, Vec<FileAccess>>>>,
    /// Reverse index: session_id -> set of paths the session has touched.
    by_session: Arc<RwLock<HashMap<String, HashSet<PathBuf>>>>,
}

impl FileTouchService {
    /// Create an empty file-touch tracker.
    pub(crate) fn new() -> Self {
        Self {
            touches: Arc::new(RwLock::new(HashMap::new())),
            by_session: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Record a single file access, updating both the forward and reverse
    /// indexes. The forward index is updated first (and its lock released)
    /// before the reverse index, preserving the original locking order.
    pub(crate) async fn record_touch(&self, path: PathBuf, access: FileAccess) {
        let session_id = access.session_id.clone();
        {
            let mut touches = self.touches.write().await;
            touches
                .entry(path.clone())
                .or_insert_with(Vec::new)
                .push(access);
        }
        {
            let mut by_session = self.by_session.write().await;
            by_session.entry(session_id).or_default().insert(path);
        }
    }

    /// Cloned snapshot of all accesses recorded for `path`, or `None` if the
    /// path has not been touched. Callers rely on the `Some`/`None` distinction
    /// (e.g. for logging "no touches yet" vs computing peer touches).
    pub(crate) async fn accesses_for_path(&self, path: &Path) -> Option<Vec<FileAccess>> {
        self.touches.read().await.get(path).cloned()
    }

    /// Sorted, display-formatted list of the distinct files a session has
    /// touched (empty if the session has touched nothing).
    pub(crate) async fn sorted_file_strings_for_session(&self, session_id: &str) -> Vec<String> {
        let by_session = self.by_session.read().await;
        let mut files: Vec<String> = by_session
            .get(session_id)
            .into_iter()
            .flat_map(|paths| paths.iter())
            .map(|path| path.display().to_string())
            .collect();
        files.sort();
        files
    }

    /// Cloned snapshot of the entire forward (`path -> accesses`) index.
    ///
    /// Used by read-only reporting paths (debug commands, memory accounting)
    /// that need to iterate the whole map.
    pub(crate) async fn snapshot(&self) -> HashMap<PathBuf, Vec<FileAccess>> {
        self.touches.read().await.clone()
    }

    /// Cloned snapshot of the reverse (`session_id -> paths`) index.
    pub(crate) async fn reverse_snapshot(&self) -> HashMap<String, HashSet<PathBuf>> {
        self.by_session.read().await.clone()
    }

    /// Remove every touch recorded for a session from both indexes.
    ///
    /// Uses the reverse index to bound the forward-index work to only the
    /// paths the session actually touched, falling back to a full scan if the
    /// reverse entry is missing.
    pub(crate) async fn clear_session(&self, session_id: &str) {
        let touched_paths = {
            let mut reverse = self.by_session.write().await;
            reverse.remove(session_id)
        };

        let mut touches = self.touches.write().await;
        if let Some(paths) = touched_paths {
            for path in paths {
                let mut remove_path = false;
                if let Some(accesses) = touches.get_mut(&path) {
                    accesses.retain(|access| access.session_id != session_id);
                    remove_path = accesses.is_empty();
                }
                if remove_path {
                    touches.remove(&path);
                }
            }
            return;
        }

        touches.retain(|_, accesses| {
            accesses.retain(|access| access.session_id != session_id);
            !accesses.is_empty()
        });
    }

    /// Drop accesses older than `max_age` and rebuild the reverse index from the
    /// surviving forward entries.
    pub(crate) async fn expire_older_than(&self, max_age: Duration) {
        let mut touches = self.touches.write().await;
        let now = Instant::now();
        touches.retain(|_, accesses| {
            accesses.retain(|access| now.duration_since(access.timestamp) < max_age);
            !accesses.is_empty()
        });
        let mut rebuilt_reverse_index: HashMap<String, HashSet<PathBuf>> = HashMap::new();
        for (path, accesses) in touches.iter() {
            for access in accesses {
                rebuilt_reverse_index
                    .entry(access.session_id.clone())
                    .or_default()
                    .insert(path.clone());
            }
        }
        drop(touches);
        *self.by_session.write().await = rebuilt_reverse_index;
    }
}
