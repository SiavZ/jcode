// Purpose: Run the requested reload, rebuild, update or restart when the TUI ends.
// Invariants: The new process gets the session id and the working directory of the old one.
// Outbound module/file tree:
// src/cli/hot_exec.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/hibernate_wait.rs
// ├── src/cli/hot_exec/install_update.rs
// ├── src/cli/hot_exec/restart.rs
// ├── src/cli/hot_exec/source_update.rs
// └── src/cli/selfdev.rs
use anyhow::Result;
use std::process::Command as ProcessCommand;

pub use crate::session_rebuild::{hot_rebuild, spawn_background_session_rebuild};

use crate::{build, tui::RunResult};

mod install_update;
mod restart;
mod source_update;

pub use install_update::{hot_update, run_update};
pub(super) use restart::take_local_resume;
use restart::{RestartMode, hot_restart};
pub use source_update::{
    check_for_updates, get_repo_dir, local_commits_ahead_of_upstream, run_auto_update,
};
#[cfg(test)]
pub(super) use source_update::{check_for_updates_in, claim_update_fetch_slot};

/// Re-exec must carry both the overlay (including cleared inherited runtime
/// credentials) and an explicit mode so startup defaults cannot change it.
fn reexec_command(exe: &std::path::Path) -> ProcessCommand {
    let mut cmd = jcode_env::command(exe);
    cmd.arg(crate::serverless_client::reexec_runtime_arg());
    cmd
}

pub fn has_requested_action(run_result: &RunResult) -> bool {
    run_result.reload_session.is_some()
        || run_result.rebuild_session.is_some()
        || run_result.update_session.is_some()
        || run_result.restart_session.is_some()
        || run_result.restart_local_session.is_some()
        || run_result.hibernate_session.is_some()
}

pub fn execute_requested_action(run_result: &RunResult) -> Result<()> {
    if let Some(ref reload_session_id) = run_result.reload_session {
        hot_reload(reload_session_id)?;
    }

    if let Some(ref rebuild_session_id) = run_result.rebuild_session {
        hot_rebuild(rebuild_session_id)?;
    }

    if let Some(ref update_session_id) = run_result.update_session {
        hot_update(update_session_id)?;
    }

    if let Some(ref id) = run_result.restart_local_session {
        hot_restart(id, RestartMode::Local)?;
    } else if let Some(ref id) = run_result.restart_session {
        hot_restart(id, RestartMode::Preserve)?;
    }

    if let Some(ref session_id) = run_result.hibernate_session {
        let mut cmd = super::hibernate_wait::waiter_command(session_id)?;
        crate::logging::info("Hibernating: exec into idle waiter");
        let err = crate::platform::replace_process(&mut cmd);
        return Err(anyhow::anyhow!("Failed to exec hibernation waiter: {err}"));
    }

    Ok(())
}

pub fn hot_reload(session_id: &str) -> Result<()> {
    let cwd = std::env::current_dir()?;

    crate::env::set_var("JCODE_RESUMING", "1");

    if let Ok(migrate_binary) = jcode_env::var("JCODE_MIGRATE_BINARY") {
        let binary_path = std::path::PathBuf::from(&migrate_binary);
        if binary_path.exists() {
            crate::logging::info("Migrating to stable binary...");
            let mut cmd = reexec_command(&binary_path);
            cmd.arg("--resume")
                .arg(session_id)
                .args(crate::tui::jarvis::reexec_args())
                .arg("--no-update")
                .env_remove("JCODE_MIGRATE_BINARY")
                .current_dir(cwd);
            let err = crate::platform::replace_process(&mut cmd);
            return Err(anyhow::anyhow!("Failed to exec {:?}: {}", binary_path, err));
        } else {
            crate::logging::warn(&format!(
                "Migration binary not found at {:?}, falling back to local binary",
                binary_path
            ));
        }
    }

    let is_selfdev = crate::cli::selfdev::client_selfdev_requested();
    let (exe, _label) = build::preferred_reload_candidate(is_selfdev)
        .ok_or_else(|| anyhow::anyhow!("No reloadable binary found"))?;

    if let Ok(metadata) = std::fs::metadata(&exe) {
        let age = metadata
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .map(|d| {
                let secs = d.as_secs();
                if secs < 60 {
                    format!("{} seconds ago", secs)
                } else if secs < 3600 {
                    format!("{} minutes ago", secs / 60)
                } else {
                    format!("{} hours ago", secs / 3600)
                }
            })
            .unwrap_or_else(|| "unknown".to_string());
        crate::logging::info(&format!("Reloading with binary built {}...", age));
    }

    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if !exe.exists() {
                continue;
            }
        }
        let mut cmd = reexec_command(&exe);
        if is_selfdev {
            cmd.arg("self-dev");
        }
        cmd.arg("--resume")
            .arg(session_id)
            .args(crate::tui::jarvis::reexec_args())
            // The server has already completed its handoff before the client
            // re-execs. Let the replacement client paint and accept input from
            // its startup stub immediately; the authoritative History payload
            // will repopulate the transcript after reconnect.
            .env("JCODE_RELOAD_FAST_START", "1")
            .current_dir(&cwd);
        let err = crate::platform::replace_process(&mut cmd);

        if err.kind() == std::io::ErrorKind::NotFound && attempt < 2 {
            crate::logging::warn(&format!(
                "exec attempt {} failed (ENOENT) for {:?}, retrying...",
                attempt + 1,
                exe
            ));
            continue;
        }
        return Err(anyhow::anyhow!("Failed to exec {:?}: {}", exe, err));
    }
    Err(anyhow::anyhow!(
        "Failed to exec {:?}: binary not found after retries",
        exe
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_reexec_mode(runtime: Option<&str>, expected_arg: &str) {
        let _lock = crate::storage::lock_test_env();
        const RUNTIME: &str = "JCODE_SERVERLESS_RUNTIME";
        const RESUMING: &str = "JCODE_RESUMING";
        let previous_runtime = jcode_env::var_os(RUNTIME);
        let previous_resuming = jcode_env::var_os(RESUMING);
        match runtime {
            Some(value) => crate::env::set_var(RUNTIME, value),
            None => crate::env::remove_var(RUNTIME),
        }
        crate::env::set_var(RESUMING, "1");

        // Inspect the command, never replace the test process or spawn a client.
        let mut cmd = reexec_command(std::path::Path::new("jcode-test-binary"));
        cmd.args(["--resume", "test-session"]);
        let args: Vec<_> = cmd.get_args().map(|arg| arg.to_os_string()).collect();
        let env: Vec<_> = cmd
            .get_envs()
            .map(|(key, value)| (key.to_os_string(), value.map(|v| v.to_os_string())))
            .collect();

        for (key, previous) in [(RUNTIME, previous_runtime), (RESUMING, previous_resuming)] {
            match previous {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }

        assert_eq!(args, [expected_arg, "--resume", "test-session"]);
        assert!(env.contains(&(RUNTIME.into(), runtime.map(Into::into))));
        assert!(env.contains(&(RESUMING.into(), Some("1".into()))));
    }

    #[test]
    fn hot_exec_local_command_preserves_mode_and_overlay_removal() {
        assert_reexec_mode(None, "--no-serverless");
    }

    #[test]
    fn hot_exec_serverless_command_preserves_mode_and_overlay_value() {
        assert_reexec_mode(Some("gateway-runtime"), "--serverless");
    }

    #[test]
    fn hot_exec_blank_runtime_command_stays_local() {
        assert_reexec_mode(Some("  "), "--no-serverless");
    }
}
