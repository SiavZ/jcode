// Purpose: Build hook invocations and encode resume commands, metadata and client runtime settings.
// Invariants: Filter runtime keys, clear stale aliases and preserve original argv for hooks without runtime context.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_client_env_vars.rs
// ├── crates/jcode-terminal-launch/src/lib_hook_commands.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-app-core/src/server/swarm_hooks.rs
// ├── crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_spawn_command.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_02.rs
// ├── crates/jcode-terminal-launch/src/windows_portable_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-tui/src/tui/app/swarm_terminal_command.rs
// └── crates/jcode-tui/src/tui/app/tui_state_panel.rs
use super::client_env_vars::CLIENT_TERMINAL_ENV_VARS;
use super::hook_commands::{expand_home, parse_hook_command};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug)]
pub struct TerminalCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub title: Option<String>,
    pub fresh_spawn: bool,
    /// What this spawn is for (e.g. "resume", "selfdev", "swarm-agent").
    /// Exported as `JCODE_SPAWN_KIND` to spawn hooks and spawned terminals.
    pub kind: Option<String>,
    /// The jcode session this terminal will run, when known.
    /// Exported as `JCODE_SPAWN_SESSION_ID`.
    pub session_id: Option<String>,
    /// Extra metadata env entries (e.g. `JCODE_SPAWN_SWARM_ID`) exported to
    /// spawn hooks and spawned terminals. Applied after the first-class
    /// `JCODE_SPAWN_*` keys, so entries here win on key collisions.
    pub extra_env: Vec<(String, String)>,
    /// Non-secret runtime identity needed by the spawned jcode client. This is
    /// deliberately separate from arbitrary spawn metadata.
    pub runtime_env: Vec<(String, String)>,
    /// Terminal-identifying env vars captured from the *client* that requested
    /// this spawn (see [`snapshot_client_terminal_env`]). When set, these
    /// override the (possibly stale) server-inherited values for the same keys
    /// and are also exported under a `JCODE_CLIENT_*` prefix so spawn/focus
    /// hooks can target the terminal the user is actually attached to (#405).
    pub client_terminal_env: Vec<(String, String)>,
}

impl TerminalCommand {
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            title: None,
            fresh_spawn: false,
            kind: None,
            session_id: None,
            extra_env: Vec::new(),
            runtime_env: Vec::new(),
            client_terminal_env: Vec::new(),
        }
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn fresh_spawn(mut self) -> Self {
        self.fresh_spawn = true;
        self
    }

    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    pub fn session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn spawn_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_env.push((key.into(), value.into()));
        self
    }

    /// Attach the explicit non-secret runtime identity for the child client.
    /// Unknown keys are ignored so arbitrary metadata cannot enter its env.
    pub fn runtime_env(mut self, env: Vec<(String, String)>) -> Self {
        self.runtime_env = env
            .into_iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .collect();
        self
    }

    /// Attach the client's terminal-identifying env snapshot (see
    /// [`snapshot_client_terminal_env`]) so the spawn follows the terminal the
    /// requesting client is attached to instead of the server's stale env.
    pub fn client_terminal_env(mut self, env: Vec<(String, String)>) -> Self {
        self.client_terminal_env = env;
        self
    }
}

/// Small allowlist of non-secret settings that select the local jcode runtime.
pub const RUNTIME_ENV_VARS: &[&str] = &[
    "JCODE_HOME",
    "JCODE_RUNTIME_DIR",
    "JCODE_SOCKET",
    "JCODE_API_SOCKET",
    "JCODE_NO_AUTO_UPDATE",
];

pub(super) fn terminal_env_var(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            eprintln!("Ignoring non-Unicode terminal setting {key}");
            None
        }
    }
}

/// Snapshot the current process's terminal-identifying env vars (see
/// [`CLIENT_TERMINAL_ENV_VARS`]). Only vars that are actually set are included,
/// so the map is empty when nothing identifies the terminal.
pub fn snapshot_client_terminal_env() -> Vec<(String, String)> {
    CLIENT_TERMINAL_ENV_VARS
        .iter()
        .filter_map(|&key| terminal_env_var(key).map(|value| (key.to_string(), value)))
        .collect()
}

/// Replace inherited terminal identity with an authoritative client snapshot.
///
/// Removing every known key first is important for a shared server: an empty
/// client snapshot must not leak the pane that happened to start the server.
/// Aliases let integrations explicitly distinguish client values from other
/// process environment while native names preserve existing hook behavior.
pub fn apply_client_terminal_env(cmd: &mut Command, env: &[(String, String)]) {
    for key in CLIENT_TERMINAL_ENV_VARS {
        cmd.env_remove(key);
        cmd.env_remove(format!("JCODE_CLIENT_{key}"));
    }
    for (key, value) in env {
        if CLIENT_TERMINAL_ENV_VARS.contains(&key.as_str()) {
            cmd.env(key, value);
            cmd.env(format!("JCODE_CLIENT_{key}"), value);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnAttempt {
    pub terminal: String,
    pub program: String,
    pub args: Vec<String>,
}

pub fn sh_escape(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

pub fn shell_command(args: &[String]) -> String {
    #[cfg(unix)]
    {
        args.iter()
            .map(|arg| sh_escape(arg))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[cfg(not(unix))]
    {
        args.join(" ")
    }
}

/// The `JCODE_SPAWN_*` metadata env exported to spawn hooks and to terminals
/// launched by the built-in fallback:
///
/// - `JCODE_SPAWN_KIND`: why this spawn happened ("resume", "selfdev",
///   "swarm-agent", ...), when known.
/// - `JCODE_SPAWN_SESSION_ID`: the jcode session the window will run.
/// - `JCODE_SPAWN_TITLE`: the suggested window/tab title.
/// - `JCODE_SPAWN_CWD`: the working directory for the session.
/// - `JCODE_SPAWN_PROGRAM`: path of the jcode binary to execute.
/// - `JCODE_SPAWN_COMMAND`: the full command line, shell-escaped, for hooks
///   (like tmux) that take a single shell-command string.
///
/// `TerminalCommand::extra_env` entries (e.g. `JCODE_SPAWN_SWARM_ID`,
/// `JCODE_SPAWN_COORDINATOR_SESSION_ID`) are appended last and win collisions.
pub(super) fn spawn_metadata_env(command: &TerminalCommand, cwd: &Path) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    if let Some(kind) = &command.kind {
        env.push(("JCODE_SPAWN_KIND".to_string(), kind.clone()));
    }
    if let Some(session_id) = &command.session_id {
        env.push(("JCODE_SPAWN_SESSION_ID".to_string(), session_id.clone()));
    }
    if let Some(title) = &command.title {
        env.push(("JCODE_SPAWN_TITLE".to_string(), title.clone()));
    }
    env.push((
        "JCODE_SPAWN_CWD".to_string(),
        cwd.to_string_lossy().into_owned(),
    ));
    env.push((
        "JCODE_SPAWN_PROGRAM".to_string(),
        command.program.to_string_lossy().into_owned(),
    ));
    env.push((
        "JCODE_SPAWN_COMMAND".to_string(),
        shell_command(&command_parts(command)),
    ));

    // Re-export the requesting client's terminal env so spawn/focus hooks use
    // the client's terminal, not the server's stale startup env (#405). Each
    // var is exported both under its native name (overriding the inherited
    // value the spawned process/hook would otherwise see) and under a
    // `JCODE_CLIENT_<NAME>` alias so hooks can explicitly distinguish the
    // client's terminal from the server's.
    for (key, value) in &command.client_terminal_env {
        env.push((key.clone(), value.clone()));
        env.push((format!("JCODE_CLIENT_{key}"), value.clone()));
    }
    env.extend(command.extra_env.iter().cloned());
    env.extend(
        command
            .runtime_env
            .iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .cloned(),
    );

    env
}

/// Apply the allowlisted runtime context to a child process, scrubbing stale
/// inherited values for the keys the context does not set explicitly.
pub fn apply_runtime_env(cmd: &mut Command, runtime_env: &[(String, String)]) {
    if runtime_env.is_empty() {
        return;
    }
    cmd.env_remove("JCODE_API_SOCKET");
    cmd.env_remove("JCODE_NO_AUTO_UPDATE");
    for (key, value) in runtime_env {
        if RUNTIME_ENV_VARS.contains(&key.as_str()) {
            cmd.env(key, value);
        }
    }
}

/// Build the process invocation for an external spawn hook.
///
/// The hook command is parsed shell-style, then the target program and its
/// arguments are appended as additional argv entries (the `$TERMINAL -e`
/// convention), so `hook --flag` becomes `hook --flag <jcode> <args...>`.
/// The hook runs in the session working directory with the full
/// `JCODE_SPAWN_*` metadata env set (see [`spawn_metadata_env`]); hooks that
/// need a single shell-command string (tmux, kitty `@ launch`) can use
/// `$JCODE_SPAWN_COMMAND` instead of the appended argv. The allowlisted runtime
/// env is also available to the hook and spawned jcode child.
pub fn build_hook_spawn_command(
    hook: &str,
    command: &TerminalCommand,
    cwd: &Path,
) -> Result<Command> {
    let parts = parse_hook_command(hook)?;
    let (program, prefix_args) = parts.split_first().context("spawn hook command is empty")?;

    let mut cmd = jcode_env::command(expand_home(program));
    cmd.args(prefix_args);
    if command.runtime_env.is_empty() {
        // Preserve argv byte-for-byte for the historical no-context contract.
        cmd.arg(&command.program).args(&command.args);
    } else {
        cmd.args(command_parts(command));
    }
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if command.fresh_spawn {
        cmd.env("JCODE_FRESH_SPAWN", "1");
    }
    for (key, value) in spawn_metadata_env(command, cwd) {
        cmd.env(key, value);
    }
    apply_runtime_env(&mut cmd, &command.runtime_env);
    Ok(cmd)
}

#[cfg(any(not(unix), test))]
fn windows_arg_quote(arg: &str) -> String {
    if arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '&' | '|' | '<' | '>' | '^'))
    {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

#[cfg(any(not(unix), test))]
pub(super) fn windows_command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| windows_arg_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(unix)]
pub(super) fn command_parts(command: &TerminalCommand) -> Vec<String> {
    if command.runtime_env.is_empty() {
        return command_parts_without_runtime(command);
    }

    let mut parts = vec!["env".to_string()];
    for key in ["JCODE_API_SOCKET", "JCODE_NO_AUTO_UPDATE"] {
        if !command.runtime_env.iter().any(|(name, _)| name == key) {
            parts.extend(["-u".to_string(), key.to_string()]);
        }
    }
    if command.fresh_spawn {
        parts.push("JCODE_FRESH_SPAWN=1".to_string());
    }
    parts.extend(
        command
            .runtime_env
            .iter()
            .filter(|(key, _)| RUNTIME_ENV_VARS.contains(&key.as_str()))
            .map(|(key, value)| format!("{key}={value}")),
    );
    parts.extend(command_parts_without_runtime(command));
    parts
}

fn command_parts_without_runtime(command: &TerminalCommand) -> Vec<String> {
    std::iter::once(command.program.to_string_lossy().into_owned())
        .chain(command.args.iter().cloned())
        .collect()
}

#[cfg(not(unix))]
pub(super) fn command_parts(command: &TerminalCommand) -> Vec<String> {
    command_parts_without_runtime(command)
}

/// Build the inner `/bin/sh` script that Apple Terminal's `do script` will run.
///
/// `do script` always executes in a login shell, so we `cd` into the working
/// directory and `exec` the target command, serializing fresh-spawn and runtime
/// values because the terminal shell does not inherit the `osascript` process env.
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_terminal_inner_script(command: &TerminalCommand, cwd: &Path) -> String {
    let shell = if command.runtime_env.is_empty() && command.fresh_spawn {
        format!(
            "env JCODE_FRESH_SPAWN=1 {}",
            shell_command(&command_parts_without_runtime(command))
        )
    } else {
        shell_command(&command_parts(command))
    };
    format!("cd {} && exec {shell}", sh_escape(&cwd.to_string_lossy()))
}

/// Build the AppleScript used to create a Ghostty tab on macOS.
///
/// A running Ghostty window is expected for session forks, but the no-window
/// branch also makes Ghostty a safe configured/default launcher. The command is
/// wrapped in a login shell because Ghostty's surface `command` is an executable
/// command line, while our inner script contains `cd`, `exec`, and env setup.
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_ghostty_applescript(command: &TerminalCommand, cwd: &Path) -> String {
    let inner = macos_terminal_inner_script(command, cwd);
    let launch = format!("/bin/bash -lc {}", sh_escape(&inner));
    let escaped_launch = launch.replace('\\', "\\\\").replace('"', "\\\"");
    let escaped_cwd = cwd
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    format!(
        "tell application \"Ghostty\"\n\
         \x20   set cfg to new surface configuration\n\
         \x20   set initial working directory of cfg to \"{escaped_cwd}\"\n\
         \x20   set command of cfg to \"{escaped_launch}\"\n\
         \x20   if (count of windows) > 0 then\n\
         \x20       set createdTab to new tab in front window with configuration cfg\n\
         \x20       select tab createdTab\n\
         \x20   else\n\
         \x20       new window with configuration cfg\n\
         \x20   end if\n\
         \x20   activate\n\
         end tell"
    )
}

/// Shell wrapper for the macOS Ghostty launch. Positional arguments keep both
/// AppleScript and shell commands opaque, including quotes and spaces.
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_ghostty_spawn_wrapper() -> &'static str {
    concat!(
        "if osascript -e \"$1\"; then exit 0; fi; ",
        "exec open -na Ghostty --args -e /bin/bash -lc \"$2\""
    )
}

/// Build the full AppleScript passed to `osascript -e` for Apple Terminal.
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_terminal_applescript(command: &TerminalCommand, cwd: &Path) -> String {
    let inner = macos_terminal_inner_script(command, cwd);
    // AppleScript string literals are double-quoted, so backslashes and double
    // quotes from the shell script must be escaped (backslashes first).
    let escaped = inner.replace('\\', "\\\\").replace('"', "\\\"");
    format!("tell application \"Terminal\"\n    activate\n    do script \"{escaped}\"\nend tell")
}
