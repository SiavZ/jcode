// Purpose: Compose a fresh terminal command to resume a swarm member with its captured launch context.
// Invariants: Forward socket, runtime and client terminal environment only from the supplied context.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/swarm_terminal_command.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// └── crates/jcode-terminal-launch/src/command.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/swarm_terminal_command.rs
// ├── crates/jcode-tui/src/tui/app/swarm_panel_key_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// └── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// Purpose: Implement swarm terminal command behavior for Jcode.
pub(super) fn swarm_agent_terminal_command(
    exe: &std::path::Path,
    session_id: &str,
    context: &jcode_app_core::session_launch::SessionSpawnContext,
) -> jcode_app_core::terminal_launch::TerminalCommand {
    let title = jcode_app_core::session_launch::resumed_window_title(session_id);
    let mut args = vec!["--fresh-spawn".into(), "--resume".into(), session_id.into()];
    if let Some(socket) = context
        .runtime_env
        .iter()
        .find(|(key, _)| key == "JCODE_SOCKET")
        .map(|(_, value)| value)
    {
        args.extend(["--socket".into(), socket.clone()]);
    }
    let mut command = jcode_app_core::terminal_launch::TerminalCommand::new(exe, args)
        .title(title)
        .fresh_spawn()
        .kind("resume")
        .session_id(session_id);
    for (key, value) in &context.extra_env {
        command = command.spawn_env(key.clone(), value.clone());
    }
    if !context.runtime_env.is_empty() {
        command = command.runtime_env(context.runtime_env.clone());
    }
    if !context.client_terminal_env.is_empty() {
        command = command.client_terminal_env(context.client_terminal_env.clone());
    }
    command
}
