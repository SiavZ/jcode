// Purpose: Post a completion to the recorded T3 thread through a bounded child process.
// Invariants: Pass content on stdin, restrict inherited environment and distinguish a timeout from confirmed failure.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/t3_thread_post.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [runtime]
// ├── external: t3 [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/t3_thread_post.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/background_tasks.rs
//! post a background-task completion to a detached session's T3 Code thread.
//!
//! Post a background-task completion to the T3 Code thread of a session that
//! no client is attached to. T3 shuts down the `jcode acp` process, and its
//! wake relay, when it closes a session; its `t3` CLI still reaches the thread.
//! Uses the `t3 thread send` CLI, like the fallback in
//! `src/cli/acp/wake_relay.rs`, but not that relay's `acp-mcp-call` first try:
//! the MCP token it needs dies with the session.

use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

use crate::session_env::T3_THREAD_KEY as THREAD_KEY;
const POST_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PostOutcome {
    Posted,
    /// Definitely not posted: the caller may deliver another way.
    Failed,
    /// Timed out: T3 may have the message, so another delivery could repeat it.
    Uncertain,
}

/// What `t3` needs to run. Everything else in the daemon's env stays out: it
/// may hold the T3 MCP token and `T3CODE_*` of the thread whose `jcode acp`
/// started the daemon, and provider API keys.
const PASSED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "USER",
    "LOGNAME",
    "LANG",
    "SystemRoot",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
];

/// `t3 thread send <thread> -` with the message on stdin. Prefers the T3
/// binary T3 named for its MCP calls (the running version; it is the `t3` CLI
/// when no entrypoint is set, else Electron running T3's server entrypoint,
/// which takes the same commands) over whichever `t3` is on the daemon's PATH.
pub(super) async fn post(
    session_id: &str,
    env: &HashMap<String, String>,
    message: &str,
) -> PostOutcome {
    let t3_command = |node: Option<&String>| {
        let mut command = jcode_env::tokio_command(node.map_or("t3", String::as_str));
        command.env_clear();
        for key in PASSED_ENV {
            if let Some(value) = jcode_env::var_os(key) {
                command.env(key, value);
            }
        }
        if node.is_some() {
            command.env("ELECTRON_RUN_AS_NODE", "1");
            if let Some(entry) = env.get("T3_ACP_MCP_ENTRYPOINT").filter(|e| !e.is_empty()) {
                command.arg(entry);
            }
        }
        command
            .args(["thread", "send", &env[THREAD_KEY], "-"])
            .envs(env.iter().filter(|(key, _)| key.starts_with("T3CODE_")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    };
    let node = env.get("T3_ACP_MCP_NODE").filter(|_| !cfg!(windows));
    let run = async {
        let mut child = match t3_command(node).spawn() {
            // The stored path is per T3 version and goes away when T3 updates.
            Err(error) if node.is_some() && error.kind() == std::io::ErrorKind::NotFound => {
                crate::logging::warn(&format!(
                    "T3's binary is gone ({error}); posting with the t3 on PATH"
                ));
                t3_command(None).spawn()?
            }
            spawned => spawned?,
        };
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(message.as_bytes()).await?;
        }
        child.wait_with_output().await
    };
    match tokio::time::timeout(POST_TIMEOUT, run).await {
        Ok(Ok(output)) if output.status.success() => {
            crate::logging::info(&format!(
                "Posted background task completion for session {session_id} to its T3 thread"
            ));
            PostOutcome::Posted
        }
        Ok(Ok(output)) => {
            crate::logging::warn(&format!(
                "Could not post background task completion for session {session_id} to its T3 thread: {}; stdout: {}; stderr: {}",
                output.status,
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim(),
            ));
            PostOutcome::Failed
        }
        Ok(Err(error)) => {
            crate::logging::warn(&format!(
                "Could not run t3 to post background task completion for session {session_id}: {error}"
            ));
            PostOutcome::Failed
        }
        Err(_) => {
            crate::logging::warn(&format!(
                "Posting background task completion for session {session_id} to its T3 thread timed out after {}s",
                POST_TIMEOUT.as_secs()
            ));
            PostOutcome::Uncertain
        }
    }
}
