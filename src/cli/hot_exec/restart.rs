// Purpose: Restart the client on the newest binary and hand over a local resume request.
// Invariants: The local resume marker is removed when it is read.
// Outbound module/file tree:
// src/cli/hot_exec/restart.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/hot_exec.rs
// └── src/cli/selfdev.rs
use anyhow::Result;
use std::process::Command as ProcessCommand;

use super::reexec_command;

pub(super) enum RestartMode {
    Preserve,
    Local,
}

const LOCAL_RESUME_ENV: &str = "JCODE_LOCAL_RESUME";

/// Only the replacement client can consume the draft. Do not pass an
/// auto-continuation instruction to the daemon, its tools or a later launch.
pub(in crate::cli) fn take_local_resume(session: Option<&str>, local: bool) -> Option<u32> {
    let marker = jcode_env::var_os(LOCAL_RESUME_ENV)?;
    crate::env::remove_var(LOCAL_RESUME_ENV);
    let Some((owner, target)) = marker.to_str().and_then(|s| s.split_once(':')) else {
        crate::logging::warn("Invalid local resume marker. Skipping continuation.");
        return None;
    };
    if !local || target.is_empty() || Some(target) != session {
        return None;
    }
    match owner.parse::<std::num::NonZeroU32>() {
        Ok(pid) => Some(pid.get()),
        Err(err) => {
            crate::logging::warn(&format!("Invalid local resume owner PID: {err}"));
            None
        }
    }
}

fn restart_command(
    exe: &std::path::Path,
    session_id: &str,
    mode: RestartMode,
    is_selfdev: bool,
) -> ProcessCommand {
    let mut cmd = match mode {
        RestartMode::Preserve => reexec_command(exe),
        RestartMode::Local => {
            let mut cmd = jcode_env::command(exe);
            // --no-serverless clears session state at startup, but socket_path()
            // still honors JCODE_SOCKET ahead of the runtime directory default.
            for key in crate::serverless_client::SERVERLESS_SESSION_ENV {
                cmd.env_remove(key);
            }
            cmd.env_remove("JCODE_SOCKET")
                .env_remove("JCODE_PER_RUN_SERVER_OWNER_PID")
                .env_remove("JCODE_SERVERLESS")
                .env_remove("JCODE_SERVERLESS_HOST")
                .env_remove("JCODE_RELOAD_FAST_START")
                .env(
                    LOCAL_RESUME_ENV,
                    format!("{}:{session_id}", std::process::id()),
                )
                .arg("--no-serverless");
            cmd
        }
    };
    if is_selfdev {
        cmd.arg("self-dev");
    }
    cmd.env("JCODE_RESUMING", "1")
        .arg("--resume")
        .arg(session_id)
        .args(crate::tui::jarvis::reexec_args());
    cmd
}

pub(super) fn hot_restart(session_id: &str, mode: RestartMode) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let exe = std::env::current_exe()?;
    let is_selfdev = crate::cli::selfdev::client_selfdev_requested();
    crate::logging::info(&format!("Restarting with current binary: {:?}", exe));
    let mut cmd = restart_command(&exe, session_id, mode, is_selfdev);
    cmd.current_dir(cwd);
    let err = crate::platform::replace_process(&mut cmd);

    Err(anyhow::anyhow!("Failed to exec {:?}: {}", exe, err))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hot_restart_local_drops_serverless_route_and_grant() {
        let _lock = crate::storage::lock_test_env();
        let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", "/tmp/jcode-serverless-42.sock");
        let _owner = jcode_env::EnvVarGuard::set("JCODE_PER_RUN_SERVER_OWNER_PID", "42");
        let _runtime = jcode_env::EnvVarGuard::set("JCODE_SERVERLESS_RUNTIME", "serverless");
        let _grant = jcode_env::EnvVarGuard::set("JCODE_SERVERLESS_GRANT", "test-grant");
        let _dir = jcode_env::EnvVarGuard::set("JCODE_RUNTIME_DIR", "local-runtime");
        let exe = std::env::current_exe().unwrap();
        let cmd = restart_command(&exe, "session_test", RestartMode::Local, false);
        assert_eq!(cmd.get_program(), exe.as_os_str());
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(&args[..3], ["--no-serverless", "--resume", "session_test"]);
        let marker = format!("{}:session_test", std::process::id());
        assert!(
            cmd.get_envs().any(|(key, value)| key == LOCAL_RESUME_ENV
                && value == Some(std::ffi::OsStr::new(&marker)))
        );
        assert!(
            !args
                .iter()
                .any(|arg| *arg == "--serverless" || *arg == "--socket")
        );
        for key in [
            "JCODE_SOCKET",
            "JCODE_PER_RUN_SERVER_OWNER_PID",
            "JCODE_SERVERLESS",
            "JCODE_SERVERLESS_HOST",
            "JCODE_SERVERLESS_GRANT",
        ]
        .into_iter()
        .chain(
            crate::serverless_client::SERVERLESS_SESSION_ENV
                .iter()
                .copied(),
        ) {
            assert!(
                cmd.get_envs().any(|(k, v)| k == key && v.is_none()),
                "{key}"
            );
        }
        assert!(
            cmd.get_envs().any(|(k, v)| k == "JCODE_RUNTIME_DIR"
                && v == Some(std::ffi::OsStr::new("local-runtime")))
        );
        assert_eq!(
            jcode_env::var("JCODE_SERVERLESS_GRANT").unwrap(),
            "test-grant"
        );
    }

    #[test]
    fn hot_restart_local_marker_is_session_scoped_and_consumed_before_spawn() {
        let _lock = crate::storage::lock_test_env();
        for (marker, local, expected) in [
            ("42:session_test", true, Some(42)),
            ("42:session_test", false, None),
            ("42:other", true, None),
            ("0:session_test", true, None),
            ("invalid:session_test", true, None),
            ("4294967296:session_test", true, None),
            ("session_test", true, None),
        ] {
            let _marker = jcode_env::EnvVarGuard::set(LOCAL_RESUME_ENV, marker);
            assert_eq!(take_local_resume(Some("session_test"), local), expected);
            assert!(jcode_env::var_os(LOCAL_RESUME_ENV).is_none());
            assert!(take_local_resume(Some("session_test"), true).is_none());
        }
    }

    #[test]
    fn hot_restart_preserves_serverless_socket_and_selfdev() {
        let _lock = crate::storage::lock_test_env();
        let _runtime = jcode_env::EnvVarGuard::set("JCODE_SERVERLESS_RUNTIME", "serverless");
        let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", "private.sock");
        let cmd = restart_command(
            std::path::Path::new("jcode"),
            "session_test",
            RestartMode::Preserve,
            true,
        );
        let args: Vec<_> = cmd.get_args().take(4).collect();
        assert_eq!(
            args,
            ["--serverless", "self-dev", "--resume", "session_test"]
        );
        assert!(
            cmd.get_envs().any(
                |(k, v)| k == "JCODE_SOCKET" && v == Some(std::ffi::OsStr::new("private.sock"))
            )
        );
    }
}
