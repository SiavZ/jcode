// Purpose: Build and launch commands for fresh windows, local and imported sessions and SSH children.
// Invariants: Carry the selected runtime and socket through local resumes and use imported session identifiers for foreign histories.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cloud_resume_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance_merge.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// └── crates/jcode-tui/src/tui/app/tui_state_panel.rs
use crate::tui::session_picker::ResumeTarget;
use std::path::{Path, PathBuf};
pub(in crate::tui::app) fn launch_client_executable() -> PathBuf {
    crate::build::client_update_candidate(jcode_selfdev_types::client_selfdev_requested())
        .map(|(path, _label)| path)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("jcode"))
}

/// Spawn a new terminal window that resumes a jcode session.
/// Returns Ok(true) if a terminal was successfully launched, Ok(false) if no terminal found.
pub(super) fn resume_invocation_args(session_id: &str, socket: Option<&str>) -> Vec<String> {
    if let Some(lease) = crate::storage::read_session_lease(session_id)
        && let Some(host) = lease.away_host
    {
        return remote_resume_invocation_args(session_id, &host, lease.repo_root.as_deref());
    }
    local_resume_invocation_args(session_id, socket, current_process_is_serverless())
}

/// Whether this client runs against the serverless runtime. `--serverless`
/// sets `JCODE_SERVERLESS_RUNTIME` and `--no-serverless` clears it.
fn current_process_is_serverless() -> bool {
    jcode_env::var("JCODE_SERVERLESS_RUNTIME").is_ok_and(|value| !value.trim().is_empty())
}

/// Spawned windows (fork, review, transfer, ...) keep the parent's runtime.
/// Without an explicit flag the child falls back to the configured default,
/// so forking a local session could silently land on serverless.
pub(super) fn local_resume_invocation_args(
    session_id: &str,
    socket: Option<&str>,
    serverless: bool,
) -> Vec<String> {
    let mut args = vec![
        "--fresh-spawn".to_string(),
        "--resume".to_string(),
        session_id.to_string(),
    ];
    let socket = socket.filter(|s| !s.trim().is_empty());
    if !serverless {
        args.push("--no-serverless".to_string());
    } else if socket.is_none() {
        args.push("--serverless".to_string());
    }
    if let Some(socket) = socket {
        args.push("--socket".to_string());
        args.push(socket.to_string());
    }
    args
}

fn remote_resume_invocation_args(
    session_id: &str,
    host: &str,
    working_dir: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["--fresh-spawn".into(), "--ssh".into(), host.into()];
    if let Ok(binary) = jcode_env::var("JCODE_CLOUD_REMOTE_BINARY") {
        args.extend(["--ssh-binary".into(), binary]);
    }
    if let Some(dir) = working_dir {
        args.extend(["--remote-working-dir".into(), dir.into()]);
    }
    args.extend(["--resume".into(), session_id.into()]);
    args
}

/// Arguments that attach a second client to a session on the SSH host this
/// client is already displaying. Everything is passed explicitly because the
/// window may be opened by the companion, which does not share our env.
pub(in crate::tui::app) fn ssh_child_invocation_args(session_id: &str) -> Vec<String> {
    let host = crate::tui::ssh_remote_host().unwrap_or_default();
    let mut args = vec!["--fresh-spawn".to_string(), "--ssh".to_string(), host];
    for (flag, variable) in [
        ("--ssh-binary", "JCODE_SSH_BINARY"),
        ("--ssh-server-socket", "JCODE_SSH_SERVER_SOCKET"),
        ("--remote-working-dir", "JCODE_SSH_WORKING_DIR"),
    ] {
        if let Ok(value) = jcode_env::var(variable)
            && !value.trim().is_empty()
        {
            args.extend([flag.to_string(), value]);
        }
    }
    args.extend(["--resume".to_string(), session_id.to_string()]);
    if jcode_selfdev_types::client_selfdev_requested() {
        args.push("self-dev".to_string());
    }
    args
}

pub(in crate::tui::app) fn ssh_child_manual_command(session_id: &str) -> String {
    command_display(
        Path::new("jcode"),
        &ssh_child_invocation_args(session_id)[1..],
    )
}

/// Open another SSH client on `session_id` in a new terminal window.
pub(in crate::tui::app) fn spawn_ssh_child_in_new_terminal(
    session_id: &str,
) -> anyhow::Result<bool> {
    if cfg!(test) {
        // Never launch real terminal windows from unit tests.
        return Ok(false);
    }
    let cwd = jcode_env::var_os("JCODE_SSH_LOCAL_WORKING_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let host = crate::tui::ssh_remote_host().unwrap_or_default();
    let mut command = crate::terminal_launch::TerminalCommand::new(
        launch_client_executable(),
        ssh_child_invocation_args(session_id),
    )
    .title(format!("jcode SSH {host}"))
    // Attaching must not replay a cloud handoff from this client's env.
    .spawn_env("JCODE_CLOUD_CONTINUE_MESSAGE", "")
    .spawn_env("JCODE_CLOUD_HANDOFF_PREVIEW_SESSION", "");
    if jcode_env::var("JCODE_SSH_LOCAL_IS_SOURCE").as_deref() != Ok("1") {
        // Our cached client cwd is inherited by the child. It was never
        // authorized as a migration source, so it must not become one there.
        command = command.spawn_env("JCODE_SSH_LOCAL_INHERITED", "1");
    }
    crate::terminal_launch::spawn_command_in_new_terminal(&command, &cwd)
}

fn command_display(program: &Path, args: &[String]) -> String {
    std::iter::once(program.to_string_lossy().to_string())
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(in crate::tui::app) fn build_resume_command(
    target: &ResumeTarget,
    socket: Option<&str>,
) -> (PathBuf, Vec<String>, String) {
    match target {
        ResumeTarget::JcodeSession { session_id } => {
            let exe = launch_client_executable();
            let args = resume_invocation_args(session_id, socket);
            let title = resumed_window_title(session_id);
            (exe, args, title)
        }
        ResumeTarget::ClaudeCodeSession { session_id, .. } => {
            let exe = launch_client_executable();
            let imported_id = crate::import::imported_claude_code_session_id(session_id);
            let args = resume_invocation_args(&imported_id, socket);
            let title = format!(
                "🧵 Claude Code {}",
                jcode_core::util::truncate_str(session_id, 8)
            );
            (exe, args, title)
        }
        ResumeTarget::CodexSession { session_id, .. } => {
            let exe = launch_client_executable();
            let imported_id = crate::import::imported_codex_session_id(session_id);
            let args = resume_invocation_args(&imported_id, socket);
            let title = format!("🧠 Codex {}", jcode_core::util::truncate_str(session_id, 8));
            (exe, args, title)
        }
        ResumeTarget::PiSession { session_path } => {
            let exe = launch_client_executable();
            let imported_id = crate::import::imported_pi_session_id(session_path);
            let args = resume_invocation_args(&imported_id, socket);
            let title = format!(
                "π Pi {}",
                Path::new(session_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("session")
            );
            (exe, args, title)
        }
        ResumeTarget::OpenCodeSession { session_id, .. } => {
            let exe = launch_client_executable();
            let imported_id = crate::import::imported_opencode_session_id(session_id);
            let args = resume_invocation_args(&imported_id, socket);
            let title = format!(
                "◌ OpenCode {}",
                jcode_core::util::truncate_str(session_id, 8)
            );
            (exe, args, title)
        }
        ResumeTarget::CursorSession { session_id, .. } => {
            let exe = launch_client_executable();
            let imported_id = crate::import::imported_cursor_session_id(session_id);
            let args = resume_invocation_args(&imported_id, socket);
            let title = format!("▮ Cursor {}", jcode_core::util::truncate_str(session_id, 8));
            (exe, args, title)
        }
    }
}

pub(in crate::tui::app) fn resume_target_manual_command(
    target: &ResumeTarget,
    socket: Option<&str>,
) -> String {
    let (exe, args, _) = build_resume_command(target, socket);
    command_display(&exe, &args)
}

fn spawn_command_in_new_terminal(
    program: &Path,
    args: &[String],
    title: &str,
    cwd: &Path,
) -> anyhow::Result<bool> {
    if cfg!(test) {
        // Never launch real terminal windows from unit tests. Server-event
        // handlers (e.g. SplitResponse) call this with current_exe(), which in
        // tests is the libtest harness and would pop up a broken window.
        return Ok(false);
    }
    let mut command = crate::terminal_launch::TerminalCommand::new(program, args.to_vec())
        .title(title.to_string());
    if args.iter().any(|arg| arg == "--ssh") {
        // Resuming is an attachment, never a request to start another turn.
        command = command
            .spawn_env("JCODE_CLOUD_CONTINUE_MESSAGE", "")
            .spawn_env("JCODE_CLOUD_HANDOFF_PREVIEW_SESSION", "");
    }
    crate::terminal_launch::spawn_command_in_new_terminal(&command, cwd)
}

pub(in crate::tui::app) fn spawn_resume_target_in_new_terminal(
    target: &ResumeTarget,
    cwd: &Path,
    socket: Option<&str>,
) -> anyhow::Result<bool> {
    let (program, args, title) = build_resume_command(target, socket);
    spawn_command_in_new_terminal(&program, &args, &title, cwd)
}

/// Build the terminal command used to spawn a brand-new jcode session.
/// Split from `spawn_fresh_session_in_new_terminal` so tests can verify the
/// invocation without launching a window.
pub(super) fn build_fresh_session_command(
    socket: Option<&str>,
) -> crate::terminal_launch::TerminalCommand {
    let exe = launch_client_executable();
    let mut args = vec!["--fresh-spawn".to_string()];
    if let Some(socket) = socket.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("--socket".to_string());
        args.push(socket.to_string());
    }
    crate::terminal_launch::TerminalCommand::new(&exe, args)
        .title("jcode · new session".to_string())
        .kind("new-terminal")
        .fresh_spawn()
}

/// Spawn a brand-new jcode session in a new terminal window, staying on the
/// same server socket when one is configured. Returns Ok(true) when a terminal
/// was launched, Ok(false) when no supported terminal was found.
pub(in crate::tui::app) fn spawn_fresh_session_in_new_terminal(cwd: &Path) -> anyhow::Result<bool> {
    if cfg!(test) {
        // Never launch real terminal windows from unit tests.
        return Ok(false);
    }
    let socket = jcode_env::var("JCODE_SOCKET").ok();
    let command = build_fresh_session_command(socket.as_deref());
    crate::terminal_launch::spawn_command_in_new_terminal(&command, cwd)
}

pub(super) fn resumed_window_title(session_id: &str) -> String {
    let session_name = crate::process_title::session_name(session_id);
    let icon = crate::id::session_icon(&session_name);
    let display_title = crate::process_title::terminal_display_title_for_id(session_id);
    let session_label = crate::process_title::terminal_session_label(&session_name, None);
    let fallback_label = if let Some(server_info) =
        crate::registry::find_server_by_socket_sync(&crate::server::socket_path())
    {
        format!("jcode/{} {}", server_info.name, session_label)
    } else {
        format!("jcode {}", session_label)
    };
    crate::process_title::terminal_window_title(
        icon,
        display_title.as_deref(),
        Some(&fallback_label),
        false,
    )
}

/// Open `session_id` in a new terminal window.
///
/// Routes through `terminal_launch` on every platform. This used to be a
/// hardcoded `Ok(false)` off Unix, which made `/judge`, `/fork`, `/review`,
/// `/transfer` and crash-restore silently print "No terminal found" on Windows
/// even though the launcher already had Windows Terminal / Alacritty / WezTerm
/// detection plus a `cmd /C start` fallback (see #715).
pub(in crate::tui::app) fn spawn_in_new_terminal(
    exe: &Path,
    session_id: &str,
    cwd: &Path,
    socket: Option<&str>,
) -> anyhow::Result<bool> {
    let title = resumed_window_title(session_id);
    let args = resume_invocation_args(session_id, socket);
    spawn_command_in_new_terminal(exe, &args, &title, cwd)
}
