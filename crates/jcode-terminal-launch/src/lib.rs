// Purpose: Try terminal candidates through the caller's detached spawn callback.
// Invariants: Stop on the first successful launch, skip missing programs and return the last other spawn error.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-terminal-launch/src/lib_client_env_vars.rs
// ├── crates/jcode-terminal-launch/src/lib_hook_commands.rs
// ├── crates/jcode-terminal-launch/src/lib_spawn_command.rs
// ├── crates/jcode-terminal-launch/src/lib_tests.rs
// ├── crates/jcode-terminal-launch/src/windows_portable_tests.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: terminal-emulators [runtime]
// Inbound consuming file tree:
// crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_02.rs
// └── crates/jcode-terminal-launch/src/windows_portable_tests.rs
#![deny(unsafe_code)]
use anyhow::Result;
use std::path::Path;
use std::process::Command;

mod candidates;
mod command;
#[cfg(all(test, unix))]
use candidates::detected_resume_terminal_with_client_env;
#[cfg(unix)]
use candidates::resume_terminal_candidates_with_client_env;
#[cfg(test)]
use candidates::windows_resume_terminal_candidates_with;
pub use candidates::{detected_resume_terminal, resume_terminal_candidates};
pub use command::{
    RUNTIME_ENV_VARS, SpawnAttempt, TerminalCommand, apply_client_terminal_env, apply_runtime_env,
    build_hook_spawn_command, sh_escape, shell_command, snapshot_client_terminal_env,
};
#[cfg(test)]
use command::{macos_ghostty_applescript, windows_command_line};
#[cfg(all(test, unix))]
use command::{
    macos_ghostty_spawn_wrapper, macos_terminal_applescript, macos_terminal_inner_script,
};
#[path = "lib_client_env_vars.rs"]
mod client_env_vars;
pub use client_env_vars::{AGENT_IDENTITY_ENV_VARS, CLIENT_TERMINAL_ENV_VARS};

#[path = "lib_hook_commands.rs"]
mod hook_commands;
pub use hook_commands::expand_home;
pub use hook_commands::parse_hook_command;
#[path = "lib_spawn_command.rs"]
mod spawn_command;
use spawn_command::*;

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

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "windows_portable_tests.rs"]
mod windows_portable_tests;
