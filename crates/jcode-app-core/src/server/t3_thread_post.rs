//! Purpose: post a background-task completion to a detached session's T3 Code thread.
//!
//! Post a background-task completion to the T3 Code thread of a session that
//! no client is attached to. T3 shuts down the `jcode acp` process, and its
//! wake relay, when it closes a session; its `t3` CLI still reaches the thread.
//! Mirrors the CLI fallback of `src/cli/acp/wake_relay.rs`.

use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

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

/// `t3 thread send <thread> -` with the message on stdin. Prefers the T3
/// binary T3 named for its MCP calls (the running version; it is the `t3` CLI
/// when no entrypoint is set) over whichever `t3` is on the daemon's PATH.
pub(super) async fn post(
    session_id: &str,
    env: &HashMap<String, String>,
    message: &str,
) -> PostOutcome {
    let node = env.get("T3_ACP_MCP_NODE").filter(|_| !cfg!(windows));
    let mut command = Command::new(node.map_or("t3", String::as_str));
    if node.is_some() {
        command.env("ELECTRON_RUN_AS_NODE", "1");
        if let Some(entry) = env.get("T3_ACP_MCP_ENTRYPOINT").filter(|e| !e.is_empty()) {
            command.arg(entry);
        }
    }
    command
        .args(["thread", "send", &env[THREAD_KEY], "-"])
        // Not the MCP bearer token or other T3_* values: the CLI needs none.
        .envs(env.iter().filter(|(key, _)| key.starts_with("T3CODE_")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let run = async {
        let mut child = command.spawn()?;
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
