// Purpose: Format tool calls, results and todo gate notices for the observation panel.
// Invariants: Keep internal todo thresholds out of notices and size Markdown fences to the content.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_review/controls.rs
// ├── crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// └── crates/jcode-tui/src/tui/app/turn/execute.rs
use crate::message::ToolCall;
use crate::side_panel::{
    SidePanelPage, SidePanelPageFormat, SidePanelPageSource, SidePanelSnapshot,
};

pub(super) const OBSERVE_PAGE_ID: &str = "observe";
const OBSERVE_PAGE_TITLE: &str = "Observe";

mod events;

fn todo_gate_notice(name: &str, output: &str, is_error: bool) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if !matches!(name.as_str(), "todo" | "todowrite" | "todo_write") {
        return None;
    }

    if output.contains(crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE) {
        Some("🔍 Checking the delivery state of the finished work...")
    } else if !is_error
        && output.contains(crate::todo::TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
    {
        Some("🔍 Asking for a stronger way to verify this work...")
    } else {
        None
    }
}

fn observe_placeholder_markdown() -> String {
    "# Observe\n\nWaiting for the next tool call or tool result.\n\nThis page is transient and only shows the **latest** useful context-bearing tool activity. UI/bookkeeping tools like `side_panel`, `goal`, and todo reads/writes are skipped. It is not persisted to disk.\n".to_string()
}

fn build_observe_tool_call_markdown(tool_call: &ToolCall) -> String {
    format!(
        "# Observe\n\nLatest tool call emitted by the model.\n\n- Tool: `{}`\n- Status: running\n\n## Tool input\n{}\n",
        tool_call.name,
        fenced_block("json", &pretty_json(&tool_call.input))
    )
}

fn build_observe_tool_result_markdown(
    tool_call: &ToolCall,
    output: &str,
    is_error: bool,
    title: Option<&str>,
) -> String {
    let token_count = crate::util::estimate_tokens(output);
    let token_label = crate::util::format_approx_token_count(token_count);
    let output_chars = crate::util::format_number(output.len());
    // Keep these severity badges ASCII-only. Emoji/variation-selector glyphs
    // like ⚠️ and 🔴 are prone to width mismatches in terminal emulators and can
    // leave stale cells behind when the observe pane repaints.
    let size_note = match crate::util::approx_tool_output_token_severity(token_count) {
        crate::util::ApproxTokenSeverity::Normal => None,
        crate::util::ApproxTokenSeverity::Warning => Some(" [large]"),
        crate::util::ApproxTokenSeverity::Danger => Some(" [very large]"),
    };
    let mut markdown = format!(
        "# Observe\n\nLatest tool result added to context.\n\n- Tool: `{}`\n- Status: {}\n- Returned to context: `{}` · `{} chars`{}\n",
        tool_call.name,
        if is_error { "error" } else { "completed" },
        token_label,
        output_chars,
        size_note.unwrap_or("")
    );
    if let Some(title) = title.filter(|title| !title.trim().is_empty()) {
        markdown.push_str(&format!("- Title: `{}`\n", title.trim()));
    }
    markdown.push_str(&format!(
        "\n## Tool input\n{}\n\n## Tool output\n{}\n",
        fenced_block("json", &pretty_json(&tool_call.input)),
        fenced_block("text", if output.is_empty() { "(empty)" } else { output })
    ));
    markdown
}

fn pretty_json(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn fenced_block(language: &str, text: &str) -> String {
    let max_run = text
        .split('\n')
        .flat_map(|line| line.split(|ch| ch != '`'))
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(max_run.max(3) + 1);
    if language.trim().is_empty() {
        format!("{fence}\n{text}\n{fence}")
    } else {
        format!("{fence}{language}\n{text}\n{fence}")
    }
}

fn is_noise_tool(name: &str) -> bool {
    matches!(
        name,
        "side_panel" | "panel" | "goal" | "todo" | "todoread" | "todowrite"
    )
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todo_gate_notices_are_user_visible_without_private_thresholds() {
        let ownership = todo_gate_notice(
            "todo",
            crate::todo::TODO_OWNERSHIP_CONTINUATION_MESSAGE,
            false,
        )
        .expect("ownership gate should produce a notice");
        let feedback = todo_gate_notice(
            "todo",
            crate::todo::TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE,
            false,
        )
        .expect("closed feedback loop gate should produce a notice");

        // Assert the *intent* of each notice rather than incidental phrasing:
        // these strings get reworded, and 7a5ad004f changed "follow through"
        // to "owned end to end" without updating this test, turning it red on
        // master. What must hold is that each gate names what is being checked.
        assert!(
            ownership.contains("delivery state"),
            "ownership notice should say what is being checked: {ownership}"
        );
        assert!(
            feedback.contains("verify"),
            "feedback-loop notice should say what is being checked: {feedback}"
        );
        assert!(!ownership.chars().any(|ch| ch.is_ascii_digit()));
        assert!(!feedback.chars().any(|ch| ch.is_ascii_digit()));
        assert!(todo_gate_notice("bash", ownership, true).is_none());
    }
}
