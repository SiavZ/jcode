// Purpose: Build noninteractive shell commands and decode BashTool options for foreground, detached and background execution.
// Invariants: Apply terminal identity, scratch paths and prompt suppression to contained shells and honor explicit background timeouts.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash/progress.rs
// ├── crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash_destructive_gate.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_file_edit_hint.rs
// ├── crates/jcode-app-core/src/tool/bash_file_edit_hint_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_output.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_utf8_truncation_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/sandbox.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: chrono [runtime]
// ├── external: libc [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash/progress.rs
// ├── crates/jcode-app-core/src/tool/bash/streams.rs
// ├── crates/jcode-app-core/src/tool/bash_destructive_gate.rs
// ├── crates/jcode-app-core/src/tool/bash_output.rs
// ├── crates/jcode-app-core/src/tool/bash_promoted_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/background_timeouts.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/delete_gate.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/handoff.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/progress_reporting.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/session_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_utf8_truncation_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_session_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/sandbox_tests.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// └── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
use super::policy::sandbox::{self, SandboxPlan};
use super::{BACKGROUND_WAIT_GUIDANCE, Tool, ToolContext, ToolOutput};
use crate::background::TaskResult;
use crate::bus::{
    BackgroundTaskProgress, BackgroundTaskProgressKind, BackgroundTaskProgressSource,
};
use crate::util::truncate_str;
use anyhow::Result;
use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(unix)]
use std::fs::OpenOptions;
use std::path::Path;
#[cfg(unix)]
use std::process::Command as StdCommand;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
#[cfg(unix)]
use tokio::io::AsyncReadExt;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command as TokioCommand;

const MAX_OUTPUT_LEN: usize = 30000;
const DEFAULT_TIMEOUT_MS: u64 = 120000;
const BASH_TOOL_DESCRIPTION: &str = "Run Bash commands for builds, tests, Git, and other shell tasks. \
    Use agentgrep for code and file searches. Keep output focused.";
const WINDOWS_SHELL_TOOL_DESCRIPTION: &str = "Run Windows commands using cmd.exe syntax, not Bash. \
    Use agentgrep for code and file searches. Keep output focused.";

/// Build a clear timeout message. The `timeout` param is in milliseconds, which
/// agents frequently mistake for seconds (e.g. passing 1000 thinking it means
/// 1000s when it is 1s). Spell out the seconds equivalent and, for suspiciously
/// short timeouts, hint that the unit is milliseconds so the next attempt uses a
/// sane value instead of repeating the same mistake.
pub(super) fn timeout_message(timeout_ms: u64) -> String {
    let secs = timeout_ms as f64 / 1000.0;
    let mut msg = format!("Command timed out after {}ms ({:.1}s)", timeout_ms, secs);
    if timeout_ms <= 5000 {
        msg.push_str(
            ". Note: the `timeout` parameter is in MILLISECONDS, not seconds. \
             If you meant a longer limit, pass a larger value (e.g. 600000 = 10min) or omit `timeout`.",
        );
    }
    msg
}

/// Timeout applied to a background command.
///
/// An explicit timeout is honored as given. The 10 minute cap only bounds how
/// long a foreground call may hold the turn; a background task has no such
/// limit (and none at all when `timeout` is omitted), so clamping a requested
/// 30 minutes down to 10 killed long test runs early with a misleading
/// "timed out after 600000ms".
fn background_timeout_ms(requested: Option<u64>) -> Option<u64> {
    requested
}

fn summarize_background_command(description: Option<&str>, command: &str) -> String {
    if let Some(description) = description
        .map(str::trim)
        .filter(|description| !description.is_empty())
    {
        return truncate_str(description, 28).to_string();
    }

    let trimmed = command.trim();
    if trimmed.is_empty() {
        return "bash".to_string();
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let start = tokens
        .iter()
        .position(|token| !token.contains('='))
        .unwrap_or(0);
    let tokens = &tokens[start..];
    if tokens.is_empty() {
        return truncate_str(trimmed, 28).to_string();
    }

    let label = match tokens {
        ["python" | "python3" | "bash" | "sh" | "node", script, ..] => std::path::Path::new(script)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(script)
            .to_string(),
        ["cargo", subcommand, ..] => format!("cargo {}", subcommand),
        ["npm" | "pnpm" | "yarn", command, script, ..] if *command == "run" => {
            format!("{} {} {}", tokens[0], command, script)
        }
        [first, second, ..] => format!("{} {}", first, second),
        [first] => first.to_string(),
        [] => "bash".to_string(),
    };

    truncate_str(&label, 28).to_string()
}

mod execution;
mod foreground;
mod progress;
mod streams;
#[cfg(all(test, not(windows)))]
use progress::parse_heuristic_progress;
#[cfg(all(test, unix))]
use progress::parse_progress_marker;
pub(super) use progress::{ProgressLineUpdate, parse_progress_line};
use streams::*;

fn tool_scratch_dir() -> Option<std::path::PathBuf> {
    let dir = jcode_env::var_os("JCODE_SCRATCH_DIR")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            crate::storage::jcode_dir()
                .ok()
                .map(|dir| dir.join("scratch"))
        })?;
    crate::storage::ensure_dir(&dir).ok()?;
    Some(dir)
}

/// Every bash command is non-interactive: stdin is /dev/null (callers that
/// pipe stdin drop it immediately), common tools are told not to prompt, and
/// on unix the command runs in its own session with no controlling terminal so
/// prompts that open /dev/tty directly (sudo, ssh, git credentials) fail fast
/// instead of hanging. The agent sees the failure and reruns non-interactively.
const NON_INTERACTIVE_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_ASKPASS", "true"),
    ("SSH_ASKPASS_REQUIRE", "never"),
    ("GCM_INTERACTIVE", "never"),
    ("DEBIAN_FRONTEND", "noninteractive"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("SYSTEMD_PAGER", ""),
    ("NPM_CONFIG_YES", "true"),
    ("PIP_NO_INPUT", "1"),
];

fn configure_non_interactive(command: &mut TokioCommand) {
    command.stdin(Stdio::null());
    command.envs(NON_INTERACTIVE_ENV.iter().copied());
    command.env_remove("SSH_ASKPASS");
    // SAFETY: the hook only calls the async-signal-safe setsid wrapper.
    #[cfg(unix)]
    unsafe {
        command.pre_exec(|| {
            // New session: no controlling tty, own process group (so group
            // kills still work). Ignore failure if already a group leader.
            match jcode_sys::setsid() {
                Err(error)
                    if error.raw_os_error() == Some(libc::EPERM)
                        && jcode_sys::getpgrp() as u32 == std::process::id() =>
                {
                    Ok(())
                }
                result => result,
            }
        });
    }
}

fn configure_tool_env(command: &mut std::process::Command) {
    if let Some(dir) = tool_scratch_dir() {
        command.env("TMPDIR", &dir).env("JCODE_SCRATCH_DIR", dir);
    }
    crate::hooks::apply_current_client_terminal_env(command);
}

#[cfg(test)]
fn build_shell_command(cmd_str: &str) -> TokioCommand {
    build_contained_shell_command(cmd_str, None)
}

fn build_contained_shell_command(cmd_str: &str, sandbox: Option<&SandboxPlan>) -> TokioCommand {
    #[cfg(windows)]
    {
        // prepare() refuses Required on Windows before reaching here.
        let _ = sandbox;
        let mut cmd = jcode_env::tokio_command("cmd.exe");
        // cmd.exe does not use the standard C runtime argument-decoding rules.
        // Passing the command through `arg` makes Rust escape nested quotes for
        // CommandLineToArgvW, which can corrupt commands such as:
        //
        //     gh issue create --title "text with spaces"
        //
        // Tokio's `raw_arg` is specifically provided for `cmd.exe /C`. Wrap the
        // full command in the outer quotes expected by cmd so its inner quotes
        // reach child programs intact. `/D` disables AutoRun hooks and `/S`
        // selects the documented quote handling used with this form.
        cmd.args(["/D", "/S", "/C"])
            .raw_arg(format!("\"{cmd_str}\""));
        configure_tool_env(cmd.as_std_mut());
        configure_non_interactive(&mut cmd);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = TokioCommand::from(sandbox::shell_command(sandbox, "bash"));
        cmd.arg("-c").arg(cmd_str);
        configure_tool_env(cmd.as_std_mut());
        configure_non_interactive(&mut cmd);
        cmd
    }
}

fn configure_background_command_stdio(command: &mut TokioCommand) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
}

#[path = "bash_environment.rs"]
mod environment;
use environment::cloud_command_environment;
#[cfg(all(test, unix))]
use environment::shell_single_quote;
#[cfg(unix)]
use environment::{ProcessGroupKillGuard, wrap_repo_cargo_commands};

#[cfg(unix)]
fn build_detached_shell_wrapper(command: &str, sandbox: Option<&SandboxPlan>) -> StdCommand {
    let mut cmd = sandbox::shell_command(sandbox, "sh");
    cmd.arg("-c")
        .arg(
            r#"bash -lc "$JCODE_RELOAD_DETACH_COMMAND"; status=$?; printf '\n--- Command finished with exit code: %s ---\n' "$status"; exit "$status""#,
        )
        .env("JCODE_RELOAD_DETACH_COMMAND", command)
        .envs(NON_INTERACTIVE_ENV.iter().copied())
        .env_remove("SSH_ASKPASS");
    configure_tool_env(&mut cmd);
    cmd
}

#[path = "bash_output.rs"]
mod command_output;
use command_output::command_tool_output;
#[cfg(test)]
use command_output::format_command_output;

#[cfg(test)]
#[path = "bash_utf8_truncation_tests.rs"]
mod utf8_truncation_tests;

pub struct BashTool;

impl BashTool {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Deserialize)]
struct BashInput {
    command: String,
    #[serde(default)]
    intent: Option<String>,
    #[serde(default)]
    timeout: Option<u64>,
    #[serde(default)]
    run_in_background: Option<bool>,
    #[serde(
        default = "default_true",
        deserialize_with = "deserialize_bool_or_default::<_, true>"
    )]
    notify: bool,
    /// Omitted or null: follows `notify`, so a backgrounded task reports its
    /// completion to the model unless the caller opted out.
    #[serde(default)]
    wake: Option<bool>,
    /// For background runs: wake the agent after this many seconds with no
    /// new output and no progress events. Resets on activity.
    #[serde(default)]
    stall_wake_seconds: Option<u64>,
    /// Set only when re-issuing a call the gate refused (#604).
    #[serde(default)]
    justification: Option<String>,
}

fn default_true() -> bool {
    true
}

impl BashInput {
    fn wake(&self) -> bool {
        self.wake.unwrap_or(self.notify)
    }
}

// OpenAI strict schemas represent omitted optional arguments as explicit null.
// Serde's `default` only handles missing keys, so accept null separately while
// retaining the same defaults and rejecting non-boolean values.
fn deserialize_bool_or_default<'de, D, const DEFAULT: bool>(
    deserializer: D,
) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(DEFAULT))
}

#[path = "bash_destructive_gate.rs"]
mod destructive_gate;
use destructive_gate::destructive_command_refusal;
#[path = "bash_file_edit_hint.rs"]
mod bash_file_edit_hint;
use bash_file_edit_hint::file_edit_hint;

#[cfg(test)]
#[path = "bash_file_edit_hint_tests.rs"]
mod file_edit_hint_tests;

#[cfg(all(test, not(windows)))]
#[path = "bash_tests.rs"]
mod tests;
