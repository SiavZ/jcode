// Purpose: Build the self-dev command, acquire the per-worktree build lock and derive request ids, dedupe keys, source state and queue positions.
// Invariants: Only one holder per worktree scope gets the lock, through a nonblocking flock on Unix or exclusive file creation elsewhere, and test sessions use a fixed source state.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_requests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
use super::*;

impl SelfDevTool {
    pub(super) fn build_command(
        repo_dir: &Path,
        target: build::SelfDevBuildTarget,
    ) -> SelfDevBuildCommand {
        build::selfdev_build_command_for_target(repo_dir, target)
    }

    pub(super) fn build_lock_path(worktree_scope: &str) -> Result<PathBuf> {
        let dir = storage::jcode_dir()?.join("selfdev-build-locks");
        storage::ensure_dir(&dir)?;
        Ok(dir.join(format!("{}.lock", worktree_scope)))
    }

    #[cfg(unix)]
    pub(super) fn try_acquire_build_lock(worktree_scope: &str) -> Result<Option<BuildLockGuard>> {
        use std::fs::OpenOptions;

        let path = Self::build_lock_path(worktree_scope)?;
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)?;
        if jcode_sys::flock(&file, libc::LOCK_EX | libc::LOCK_NB).is_ok() {
            Ok(Some(BuildLockGuard {
                file: Some(file),
                path,
            }))
        } else {
            Ok(None)
        }
    }

    #[cfg(not(unix))]
    pub(super) fn try_acquire_build_lock(worktree_scope: &str) -> Result<Option<BuildLockGuard>> {
        use std::fs::OpenOptions;

        let path = Self::build_lock_path(worktree_scope)?;
        match OpenOptions::new().create_new(true).write(true).open(&path) {
            Ok(file) => Ok(Some(BuildLockGuard {
                file: Some(file),
                path,
            })),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    pub(super) fn load_session_labels(session_id: &str) -> (Option<String>, Option<String>) {
        session::Session::load(session_id)
            .map(|session| {
                let title = session.display_title().map(ToOwned::to_owned);
                (session.short_name, title)
            })
            .unwrap_or((None, None))
    }

    pub(super) fn requested_source_state(repo_dir: &Path) -> Result<build::SourceState> {
        if Self::is_test_session() {
            return Ok(build::SourceState {
                repo_scope: "test-repo-scope".to_string(),
                worktree_scope: "test-worktree-scope".to_string(),
                short_hash: "test-build".to_string(),
                full_hash: "test-build-full".to_string(),
                dirty: true,
                fingerprint: "test-fingerprint".to_string(),
                version_label: "test-build".to_string(),
                changed_paths: 0,
            });
        }
        build::current_source_state(repo_dir)
    }

    pub(super) fn newest_active_request(worktree_scope: &str) -> Result<Option<BuildRequest>> {
        Ok(BuildRequest::pending_requests_for_scope(worktree_scope)?
            .into_iter()
            .find(|request| request.state == BuildRequestState::Building))
    }

    pub(super) fn build_dedupe_key(
        source: &build::SourceState,
        command: &SelfDevBuildCommand,
    ) -> String {
        format!(
            "{}:{}:{}",
            source.worktree_scope, source.fingerprint, command.display
        )
    }

    pub(super) fn next_request_id() -> String {
        format!("selfdev-build-{}", uuid::Uuid::new_v4().simple())
    }

    pub(super) fn current_queue_position(
        request_id: &str,
        worktree_scope: &str,
    ) -> Result<Option<usize>> {
        Ok(BuildRequest::pending_requests_for_scope(worktree_scope)?
            .into_iter()
            .position(|request| request.request_id == request_id)
            .map(|index| index + 1))
    }
}
