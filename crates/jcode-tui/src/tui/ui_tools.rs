// Purpose: Declare the tool row modules and expose the tool summaries, labels and row headers that the transcript draws.
// Invariants: Names reach the rest of the UI only through the imports listed here.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_tools/batch.rs
// ├── crates/jcode-tui/src/tui/ui_tools/display_settings.rs
// ├── crates/jcode-tui/src/tui/ui_tools/patch_summary.rs
// ├── crates/jcode-tui/src/tui/ui_tools/previews.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_actions.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_agents.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_files.rs
// ├── crates/jcode-tui/src/tui/ui_tools/truncation.rs
// ├── crates/jcode-tui/src/tui/ui_tools/usage_header.rs
// └── crates/jcode-tui/src/tui/ui_tools_browser_summary.rs
#[path = "ui_tools/previews.rs"]
mod previews;
pub(super) use previews::render_batch_subcall_line;

use crate::message::ToolCall;
#[path = "ui_tools_browser_summary.rs"]
mod browser_summary;

use super::{dim_color, rgb, tool_color};
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

#[path = "ui_tools/display_settings.rs"]
mod display_settings;
pub(crate) use display_settings::{show_bash_output, show_tool_call_details};
#[cfg(test)]
pub(crate) use display_settings::{
    tests_show_bash_output_override, tests_tool_call_details_override,
};

#[path = "ui_tools/truncation.rs"]
mod truncation;
pub(super) use truncation::truncate_path_display;
use truncation::{
    truncate_end_display, truncate_middle_display, truncate_query_display, truncate_url_display,
};

#[path = "ui_tools/usage_header.rs"]
mod usage_header;
pub(super) use usage_header::{tool_header, tool_usage_label, tool_usage_suffix};

#[path = "ui_tools/summary.rs"]
mod summary;
pub(crate) use summary::get_tool_activity_detail;
#[cfg(test)]
pub(crate) use summary::get_tool_summary;
pub(super) use summary::get_tool_summary_with_budget;

#[path = "ui_tools/summary_files.rs"]
mod summary_files;

#[path = "ui_tools/summary_actions.rs"]
mod summary_actions;

#[path = "ui_tools/summary_agents.rs"]
mod summary_agents;

pub(crate) use jcode_tui_tool_display::{
    canonical_tool_name, edit_render_name, is_edit_tool_name, resolve_display_tool_name,
};

pub(super) fn tool_failure_reason(tool: Option<&ToolCall>, content: &str) -> Option<String> {
    let name = tool.map_or("", |tc| tc.name.as_str());
    let input = tool.map_or(&serde_json::Value::Null, |tc| &tc.input);
    jcode_tui_tool_display::failure_reason_for_call(name, input, content)
}

#[path = "ui_tools/batch.rs"]
mod batch;

#[cfg(test)]
pub(super) use batch::parse_batch_sub_outputs;
pub(super) use batch::{ToolStatus, summarize_batch_running_tools_compact};
pub(crate) use batch::{batch_subcall_intent, batch_subcall_params};

#[path = "ui_tools/patch_summary.rs"]
mod patch_summary;
pub(crate) use patch_summary::{
    extract_apply_patch_primary_file, extract_unified_patch_primary_file,
};
#[cfg(test)]
pub(super) use patch_summary::{summarize_apply_patch_input, summarize_unified_patch_input};

fn browser_target_summary(
    tool: &ToolCall,
    max_width: Option<usize>,
    include_text_target: bool,
) -> Option<String> {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);

    if let Some(selector) = tool.input.get("selector").and_then(|v| v.as_str()) {
        return Some(truncate_middle_display(selector, bounded(36)));
    }
    if let Some(text) = tool.input.get("contains").and_then(|v| v.as_str()) {
        return Some(format!(
            "contains '{}'",
            truncate_query_display(text, bounded(24).saturating_sub(11))
        ));
    }
    if include_text_target && let Some(text) = tool.input.get("text").and_then(|v| v.as_str()) {
        return Some(format!(
            "'{}'",
            truncate_query_display(text, bounded(26).saturating_sub(2))
        ));
    }
    match (
        tool.input.get("x").and_then(|v| v.as_f64()),
        tool.input.get("y").and_then(|v| v.as_f64()),
    ) {
        (Some(x), Some(y)) => Some(format!("@{:.0},{:.0}", x, y)),
        _ => None,
    }
}

pub(super) fn is_memory_store_tool(tc: &ToolCall) -> bool {
    match tc.name.as_str() {
        "memory" => tc
            .input
            .get("action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a == "remember"),
        _ => false,
    }
}

pub(super) fn is_memory_recall_tool(tc: &ToolCall) -> bool {
    match tc.name.as_str() {
        "memory" => tc
            .input
            .get("action")
            .and_then(|v| v.as_str())
            .is_some_and(|a| a == "recall"),
        _ => false,
    }
}
