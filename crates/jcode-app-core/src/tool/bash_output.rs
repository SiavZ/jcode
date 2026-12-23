// Purpose: Format bounded shell output and attach the exit status to failed command results.
// Invariants: Truncate on UTF-8 boundaries and preserve a missing exit code as null metadata.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_output.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tool-types/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/bash_output.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// └── crates/jcode-app-core/src/tool/bash_utf8_truncation_tests.rs
use super::{MAX_OUTPUT_LEN, ToolOutput, truncate_str};
use serde_json::json;

pub(super) fn format_command_output(mut output: String, exit_code: Option<i32>) -> String {
    if output.len() > MAX_OUTPUT_LEN {
        output = truncate_str(&output, MAX_OUTPUT_LEN).to_string();
        output.push_str("\n... (output truncated)");
    }

    match exit_code {
        Some(0) => {}
        Some(code) => output.push_str(&format!("\n\nExit code: {code}")),
        None => output.push_str("\n\nCommand terminated without an exit code"),
    }

    if output.trim().is_empty() {
        "Command completed successfully (no output)".to_string()
    } else {
        output
    }
}

/// A finished shell's tool output. A nonzero or missing exit code (a signal
/// ended the shell) also rides in `exit_code` metadata, so a background task
/// that adopted the call records the failure.
pub(super) fn command_tool_output(output: String, exit_code: Option<i32>) -> ToolOutput {
    let tool_output = ToolOutput::new(format_command_output(output, exit_code));
    if exit_code == Some(0) {
        tool_output
    } else {
        tool_output.with_metadata(json!({ "exit_code": exit_code }))
    }
}
