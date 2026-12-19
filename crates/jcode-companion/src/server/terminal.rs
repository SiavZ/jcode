// Purpose: Reconstruct terminal commands from legacy and contextual companion requests.
// Invariants: Keep the requested working directory and forward explicit runtime identity through the command allowlist.
// Outbound module/file tree:
// crates/jcode-companion/src/server/terminal.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/server/terminal.rs
// ├── crates/jcode-companion/src/server.rs
// └── crates/jcode-companion/src/server/tests.rs
use jcode_base::companion_client::CompanionRequest;
use std::path::PathBuf;

fn terminal_command_from_parts(
    mut command: jcode_base::terminal_launch::TerminalCommand,
    title: Option<String>,
    kind: Option<String>,
    session_id: Option<String>,
    env: Vec<(String, String)>,
    fresh_spawn: bool,
) -> jcode_base::terminal_launch::TerminalCommand {
    if fresh_spawn {
        command = command.fresh_spawn();
    }
    if let Some(title) = title {
        command = command.title(title);
    }
    if let Some(kind) = kind {
        command = command.kind(kind);
    }
    if let Some(session_id) = session_id {
        command = command.session_id(session_id);
    }
    for (key, value) in env {
        command = command.spawn_env(key, value);
    }
    command
}

pub(super) fn terminal_command_from_request(
    request: CompanionRequest,
) -> Option<(jcode_base::terminal_launch::TerminalCommand, PathBuf)> {
    match request {
        CompanionRequest::SpawnTerminal {
            program,
            args,
            cwd,
            title,
            kind,
            session_id,
            env,
            client_terminal_env,
        } => Some((
            terminal_command_from_parts(
                jcode_base::terminal_launch::TerminalCommand::new(program, args)
                    .client_terminal_env(client_terminal_env),
                title,
                kind,
                session_id,
                env,
                false,
            ),
            cwd,
        )),
        CompanionRequest::SpawnTerminalWithRuntime {
            program,
            args,
            cwd,
            title,
            kind,
            session_id,
            env,
            client_terminal_env,
            runtime_env,
            fresh_spawn,
        } => Some((
            terminal_command_from_parts(
                jcode_base::terminal_launch::TerminalCommand::new(program, args)
                    .client_terminal_env(client_terminal_env)
                    .runtime_env(runtime_env),
                title,
                kind,
                session_id,
                env,
                fresh_spawn,
            ),
            cwd,
        )),
        _ => None,
    }
}
