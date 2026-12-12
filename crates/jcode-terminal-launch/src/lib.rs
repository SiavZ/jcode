#![deny(unsafe_code)]
use anyhow::Result;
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

#[path = "lib_client_env_vars.rs"]
mod client_env_vars;
pub use client_env_vars::{AGENT_IDENTITY_ENV_VARS, CLIENT_TERMINAL_ENV_VARS};

/// Snapshot the current process's terminal-identifying env vars (see
/// [`CLIENT_TERMINAL_ENV_VARS`]). Only vars that are actually set are included,
/// so the map is empty when nothing identifies the terminal.
pub fn snapshot_client_terminal_env() -> Vec<(String, String)> {
    CLIENT_TERMINAL_ENV_VARS
        .iter()
        .filter_map(|&key| {
            jcode_env::var(key)
                .ok()
                .map(|value| (key.to_string(), value))
        })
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

fn push_unique_terminal(candidates: &mut Vec<String>, term: impl Into<String>) {
    let term = term.into();
    if term.trim().is_empty() {
        return;
    }
    if !candidates.iter().any(|candidate| candidate == &term) {
        candidates.push(term);
    }
}

#[cfg(unix)]
fn terminal_env_value(client_terminal_env: &[(String, String)], key: &str) -> Option<String> {
    if client_terminal_env.is_empty() {
        return jcode_env::var(key).ok().filter(|value| !value.is_empty());
    }

    client_terminal_env
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

#[cfg(unix)]
fn detected_resume_terminal_with_client_env(
    client_terminal_env: &[(String, String)],
) -> Option<String> {
    let is_set = |key| terminal_env_value(client_terminal_env, key).is_some();
    // Herdr is a terminal multiplexer, so headed sessions should remain in the
    // workspace that requested them instead of escaping into the underlying
    // emulator. Prefer it even when the pane also advertises kitty/wezterm.
    if is_set("HERDR_ENV") && is_set("HERDR_PANE_ID") {
        return Some("herdr".to_string());
    }
    if is_set("HANDTERM_SESSION") || is_set("HANDTERM_PID") {
        return Some("handterm".to_string());
    }
    if terminal_env_value(client_terminal_env, "TERM_PROGRAM")
        .is_some_and(|value| value.eq_ignore_ascii_case("handterm"))
    {
        return Some("handterm".to_string());
    }
    if is_set("ZELLIJ") && (is_set("ZELLIJ_PANE_ID") || is_set("ZELLIJ_SESSION_NAME")) {
        return Some("zellij".to_string());
    }
    if is_set("STY") {
        return Some("screen".to_string());
    }
    if is_set("KITTY_PID") {
        return Some("kitty".to_string());
    }
    if is_set("WEZTERM_EXECUTABLE") || is_set("WEZTERM_PANE") {
        return Some("wezterm".to_string());
    }
    if is_set("ALACRITTY_WINDOW_ID") {
        return Some("alacritty".to_string());
    }
    if is_set("GHOSTTY_RESOURCES_DIR") || is_set("GHOSTTY_BIN_DIR") {
        return Some("ghostty".to_string());
    }

    let term_program = terminal_env_value(client_terminal_env, "TERM_PROGRAM")
        .map(|value| value.to_ascii_lowercase());
    if let Some(term) = match term_program.as_deref() {
        Some("ghostty") => Some("ghostty"),
        Some("kitty") => Some("kitty"),
        Some("wezterm") => Some("wezterm"),
        Some("alacritty") => Some("alacritty"),
        _ => None,
    } {
        return Some(term.to_string());
    }

    #[cfg(target_os = "macos")]
    {
        match term_program.as_deref() {
            Some("iterm.app") | Some("iterm2") => Some("iterm2".to_string()),
            Some("apple_terminal") | Some("terminal") => Some("terminal".to_string()),
            _ => None,
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn macos_app_installed(app_name: &str) -> bool {
    let system_app = Path::new("/Applications").join(app_name);
    if system_app.is_dir() {
        return true;
    }
    if let Some(home) = jcode_env::home_dir()
        && home.join("Applications").join(app_name).is_dir()
    {
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
fn macos_current_terminal_is(term: &str) -> bool {
    detected_resume_terminal().as_deref() == Some(term)
}

#[cfg(target_os = "macos")]
fn macos_should_try_app_terminal(term: &str) -> bool {
    match term {
        "ghostty" => macos_current_terminal_is("ghostty") || macos_app_installed("Ghostty.app"),
        "kitty" => {
            macos_current_terminal_is("kitty")
                || macos_app_installed("kitty.app")
                || macos_app_installed("Kitty.app")
        }
        "wezterm" => {
            macos_current_terminal_is("wezterm")
                || macos_app_installed("WezTerm.app")
                || macos_app_installed("wezterm.app")
        }
        "alacritty" => {
            macos_current_terminal_is("alacritty") || macos_app_installed("Alacritty.app")
        }
        "iterm2" => {
            macos_current_terminal_is("iterm2")
                || macos_app_installed("iTerm.app")
                || macos_app_installed("iTerm2.app")
        }
        // Apple Terminal ships with every macOS install, so it is the guaranteed
        // last-resort fallback and is always worth trying.
        "terminal" => true,
        _ => true,
    }
}

/// Ordered macOS terminal preference list used when spawning a new window.
///
/// Earlier entries are preferred. Apple's built-in `Terminal.app` is intentionally
/// last because it is the guaranteed fallback that exists on every macOS install,
/// while the modern terminals above it are only attempted when actually
/// installed (or currently in use). See `macos_should_try_app_terminal`.
#[cfg(target_os = "macos")]
const MACOS_TERMINAL_PREFERENCE: &[&str] = &[
    "ghostty",
    "kitty",
    "wezterm",
    "alacritty",
    "iterm2",
    "terminal",
];

#[cfg(unix)]
pub fn detected_resume_terminal() -> Option<String> {
    detected_resume_terminal_with_client_env(&[])
}

#[cfg(not(unix))]
pub fn detected_resume_terminal() -> Option<String> {
    if jcode_env::var("WT_SESSION").is_ok() {
        return Some("wt".to_string());
    }
    if jcode_env::var("WEZTERM_EXECUTABLE").is_ok() || jcode_env::var("WEZTERM_PANE").is_ok() {
        return Some("wezterm".to_string());
    }
    if jcode_env::var("ALACRITTY_WINDOW_ID").is_ok() {
        return Some("alacritty".to_string());
    }
    None
}

#[cfg(unix)]
fn resume_terminal_candidates_with_client_env(
    client_terminal_env: &[(String, String)],
    configured_terminal: Option<&str>,
) -> Vec<String> {
    let mut candidates = Vec::new();
    if let Some(term) = configured_terminal {
        push_unique_terminal(&mut candidates, term);
    }

    // A tmux client already owns the user's terminal layout. Prefer a pane in
    // that exact client over opening another emulator window. Explicit
    // JCODE_TERMINAL and configured spawn hooks still take precedence.
    let in_herdr = terminal_env_value(client_terminal_env, "HERDR_ENV").is_some()
        && terminal_env_value(client_terminal_env, "HERDR_PANE_ID").is_some();
    let in_inner_multiplexer = in_herdr
        || terminal_env_value(client_terminal_env, "ZELLIJ").is_some()
        || terminal_env_value(client_terminal_env, "STY").is_some();
    if !in_inner_multiplexer
        && terminal_env_value(client_terminal_env, "TMUX").is_some()
        && terminal_env_value(client_terminal_env, "TMUX_PANE").is_some()
    {
        push_unique_terminal(&mut candidates, "tmux");
    }
    if let Some(term) = detected_resume_terminal_with_client_env(client_terminal_env) {
        push_unique_terminal(&mut candidates, term);
    }

    #[cfg(target_os = "macos")]
    {
        for &term in MACOS_TERMINAL_PREFERENCE {
            if macos_should_try_app_terminal(term) {
                push_unique_terminal(&mut candidates, term);
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        for term in [
            "handterm",
            "ghostty",
            "kitty",
            "wezterm",
            "alacritty",
            "gnome-terminal",
            "konsole",
            "xterm",
            "foot",
        ] {
            push_unique_terminal(&mut candidates, term);
        }
    }

    candidates
}

#[cfg(any(not(unix), test))]
fn windows_resume_terminal_candidates_with(
    configured_terminal: Option<String>,
    detected_terminal: Option<String>,
) -> Vec<String> {
    let mut candidates = Vec::new();
    if let Some(term) = configured_terminal {
        push_unique_terminal(&mut candidates, term);
    }
    if let Some(term) = detected_terminal {
        push_unique_terminal(&mut candidates, term);
    }
    for term in ["alacritty", "wt", "wezterm", "cmd"] {
        push_unique_terminal(&mut candidates, term);
    }
    candidates
}

#[cfg(unix)]
pub fn resume_terminal_candidates() -> Vec<String> {
    let configured_terminal = jcode_env::var("JCODE_TERMINAL").ok();
    resume_terminal_candidates_with_client_env(&[], configured_terminal.as_deref())
}

#[cfg(not(unix))]
pub fn resume_terminal_candidates() -> Vec<String> {
    // Read the configured terminal explicitly (rather than `.ok()`) to keep
    // this file's swallowed-error budget at its recorded level.
    let mut configured_terminal = None;
    if let Ok(term) = jcode_env::var("JCODE_TERMINAL") {
        configured_terminal = Some(term);
    }
    windows_resume_terminal_candidates_with(configured_terminal, detected_resume_terminal())
}

pub fn spawn_command_in_new_terminal_with(
    command: &TerminalCommand,
    cwd: &Path,
    spawn_detached: impl FnMut(&mut Command) -> std::io::Result<()>,
) -> Result<bool> {
    #[cfg(unix)]
    let candidates = {
        let configured_terminal = jcode_env::var("JCODE_TERMINAL").ok();
        resume_terminal_candidates_with_client_env(
            &command.client_terminal_env,
            configured_terminal.as_deref(),
        )
    };
    #[cfg(not(unix))]
    let candidates = resume_terminal_candidates();
    spawn_command_with_candidates(command, cwd, candidates, spawn_detached)
}

fn spawn_command_with_candidates(
    command: &TerminalCommand,
    cwd: &Path,
    candidates: Vec<String>,
    mut spawn_detached: impl FnMut(&mut Command) -> std::io::Result<()>,
) -> Result<bool> {
    let mut last_spawn_error: Option<std::io::Error> = None;

    for term in candidates {
        let Some(mut cmd) = build_spawn_command(&term, command, cwd) else {
            continue;
        };

        match spawn_detached(&mut cmd) {
            Ok(_) => return Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => last_spawn_error = Some(err),
        }
    }

    if let Some(err) = last_spawn_error {
        Err(err.into())
    } else {
        Ok(false)
    }
}

#[path = "lib_hook_commands.rs"]
mod hook_commands;
pub use hook_commands::expand_home;
pub use hook_commands::parse_hook_command;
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
fn spawn_metadata_env(command: &TerminalCommand, cwd: &Path) -> Vec<(String, String)> {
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
    let (program, prefix_args) = parts
        .split_first()
        .expect("parse_hook_command guarantees at least one part");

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

#[path = "lib_spawn_command.rs"]
mod spawn_command;
use spawn_command::*;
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
fn windows_command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| windows_arg_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(unix)]
fn command_parts(command: &TerminalCommand) -> Vec<String> {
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
fn command_parts(command: &TerminalCommand) -> Vec<String> {
    command_parts_without_runtime(command)
}

/// Build the inner `/bin/sh` script that Apple Terminal's `do script` will run.
///
/// `do script` always executes in a login shell, so we `cd` into the working
/// directory and `exec` the target command, serializing fresh-spawn and runtime
/// values because the terminal shell does not inherit the `osascript` process env.
#[cfg(any(target_os = "macos", test))]
fn macos_terminal_inner_script(command: &TerminalCommand, cwd: &Path) -> String {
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
fn macos_ghostty_applescript(command: &TerminalCommand, cwd: &Path) -> String {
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
fn macos_ghostty_spawn_wrapper() -> &'static str {
    concat!(
        "if osascript -e \"$1\"; then exit 0; fi; ",
        "exec open -na Ghostty --args -e /bin/bash -lc \"$2\""
    )
}

/// Build the full AppleScript passed to `osascript -e` for Apple Terminal.
#[cfg(any(target_os = "macos", test))]
fn macos_terminal_applescript(command: &TerminalCommand, cwd: &Path) -> String {
    let inner = macos_terminal_inner_script(command, cwd);
    // AppleScript string literals are double-quoted, so backslashes and double
    // quotes from the shell script must be escaped (backslashes first).
    let escaped = inner.replace('\\', "\\\\").replace('"', "\\\"");
    format!("tell application \"Terminal\"\n    activate\n    do script \"{escaped}\"\nend tell")
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "windows_portable_tests.rs"]
mod windows_portable_tests;
