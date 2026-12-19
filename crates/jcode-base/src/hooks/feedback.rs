// Purpose: Collect bounded output from configured feedback commands in declaration order.
// Invariants: Capture client context once and omit failures or empty output without losing other feedback.
// Outbound module/file tree:
// crates/jcode-base/src/hooks/feedback.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/process.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/logging.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/hooks/feedback.rs
// ├── crates/jcode-base/src/hooks.rs
// └── crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs

use super::{
    FEEDBACK_LIMIT, HookEvent, build_hook_process, hook_commands, process, truncate_bytes,
};

/// Run the `post_tool_feedback` hooks for a completed tool call, in
/// declaration order, and collect what they print to stdout.
///
/// Each hook receives the event env vars plus the full tool input JSON on
/// stdin. Trimmed stdout (capped at 8 KB per hook) is returned regardless of
/// exit code, because linters conventionally exit non-zero when they report
/// findings. Timeouts, spawn failures, and empty stdout contribute nothing.
pub async fn run_post_tool_feedback(event: &HookEvent, tool_input_json: &str) -> Option<String> {
    let mut event = event.clone();
    super::context::capture_event_context(&mut event);
    let command_lines = hook_commands("post_tool_feedback");
    if command_lines.is_empty() {
        return None;
    }
    let timeout = std::time::Duration::from_millis(
        crate::config::config()
            .hooks
            .post_tool_feedback_timeout_ms
            .max(1),
    );
    let mut sections = Vec::new();
    for command_line in command_lines {
        if let Some(text) =
            run_post_tool_feedback_command(&command_line, &event, tool_input_json, timeout).await
        {
            sections.push(text);
        }
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}

async fn run_post_tool_feedback_command(
    command_line: &str,
    event: &HookEvent,
    tool_input_json: &str,
    timeout: std::time::Duration,
) -> Option<String> {
    let std_cmd = match build_hook_process(command_line, event) {
        Ok(cmd) => cmd,
        Err(error) => {
            crate::logging::warn(&format!(
                "Hook 'post_tool_feedback' command '{command_line}' is invalid: {error}"
            ));
            return None;
        }
    };
    let output = match process::run(std_cmd, tool_input_json.as_bytes(), timeout).await {
        Ok(output) => output,
        Err(error) => {
            crate::logging::warn(&format!(
                "Hook 'post_tool_feedback' command '{command_line}' failed: {error}"
            ));
            return None;
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let text = stdout.trim();
    if text.is_empty() {
        return None;
    }
    let mut text = truncate_bytes(text, FEEDBACK_LIMIT).to_string();
    if text.len() < stdout.trim().len() {
        text.push_str("\n[feedback truncated]");
    }
    Some(text)
}
