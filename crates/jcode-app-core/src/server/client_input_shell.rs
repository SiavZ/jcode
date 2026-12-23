// Purpose: Run a shell request in the attached agent’s working directory and report its result.
// Invariants: Release the agent lock before starting the process and send its outcome before the matching completion event.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_input_shell.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/input_shell_output.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: shell [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_input_shell.rs
// └── crates/jcode-app-core/src/server/client_actions.rs
use super::input_shell_output::{build_input_shell_command, combine_input_shell_output};
use super::{Agent, ServerEvent};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Mutex, mpsc};

pub(in crate::server) fn handle_input_shell(
    id: u64,
    command: String,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let agent = Arc::clone(agent);
    let tx = client_event_tx.clone();

    crate::runtime_activity::spawn(async move {
        let cwd = {
            let agent_guard = agent.lock().await;
            agent_guard.working_dir().map(|dir| dir.to_string())
        };

        let started = Instant::now();
        let mut cmd = build_input_shell_command(&command);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = cwd.as_ref() {
            cmd.current_dir(dir);
        }

        let result = match cmd.output().await {
            Ok(output) => {
                let (combined_output, truncated) =
                    combine_input_shell_output(&output.stdout, &output.stderr);
                crate::message::InputShellResult {
                    command,
                    cwd,
                    output: combined_output,
                    exit_code: output.status.code(),
                    duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    truncated,
                    failed_to_start: false,
                }
            }
            Err(error) => crate::message::InputShellResult {
                command,
                cwd,
                output: format!("Failed to run command: {}", error),
                exit_code: None,
                duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                truncated: false,
                failed_to_start: true,
            },
        };

        if tx.send(ServerEvent::InputShellResult { result }).is_err() {
            crate::logging::debug("Client disconnected before input shell result delivery");
        }
        if tx.send(ServerEvent::Done { id }).is_err() {
            crate::logging::debug("Client disconnected before input shell completion");
        }
    });
}
