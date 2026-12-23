// Purpose: Resolve the session, repository, binary and wait limits that self-dev actions share.
// Invariants: Invalid or zero wait overrides use the default.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/dispatch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/launch.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_timeout_tests.rs
// └── crates/jcode-app-core/src/tool/selfdev/setup.rs
use super::SelfDevTool;
use crate::{build, session};
use anyhow::Result;

impl SelfDevTool {
    pub(super) fn is_test_session() -> bool {
        build::is_selfdev_test_session()
    }

    pub(super) fn reload_timeout_secs() -> u64 {
        jcode_env::var("JCODE_SELFDEV_RELOAD_TIMEOUT_SECS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|secs| *secs > 0)
            .unwrap_or(15)
    }

    /// How long `build-reload` waits inline for the queued build (and any
    /// builds ahead of it in the queue) to finish before giving up and telling
    /// the agent to reload manually.
    pub(super) fn build_reload_wait_secs() -> u64 {
        jcode_env::var("JCODE_SELFDEV_BUILD_WAIT_SECS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|secs| *secs > 0)
            .unwrap_or(1800)
    }

    pub(super) fn session_is_selfdev(session_id: &str) -> bool {
        session::Session::load(session_id)
            .map(|session| session.is_canary)
            .unwrap_or(false)
    }

    /// Guidance returned when a self-dev-only action is requested from a regular
    /// session. Points the agent at `selfdev enter` to get the full toolset.
    pub(super) fn selfdev_only_action_message(action: &str) -> String {
        format!(
            "`selfdev {action}` is only available inside a self-dev session. \
             Run `selfdev enter` first (optionally with a `prompt`) to open a \
             self-dev session, which exposes builds, tests, reloads, and the \
             debug socket."
        )
    }

    pub(super) fn resolve_repo_dir(
        working_dir: Option<&std::path::Path>,
    ) -> Option<std::path::PathBuf> {
        if let Some(dir) = working_dir {
            for ancestor in dir.ancestors() {
                if build::is_jcode_repo(ancestor) {
                    return Some(ancestor.to_path_buf());
                }
            }
        }

        build::get_repo_dir()
    }

    pub(super) fn launch_binary() -> Result<std::path::PathBuf> {
        build::client_update_candidate(true)
            .map(|(path, _label)| path)
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| anyhow::anyhow!("Could not resolve jcode executable to launch"))
    }
}
