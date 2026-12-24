// Purpose: Describe a tool call in one short line and pick the summary for each tool.
// Invariants: Return an empty summary while the arguments are still streaming.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/summary.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_tools/display_settings.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_actions.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_agents.rs
// ├── crates/jcode-tui/src/tui/ui_tools/summary_files.rs
// ├── crates/jcode-tui/src/tui/ui_tools/truncation.rs
// └── crates/jcode-tui/src/tui/ui_tools_browser_summary.rs
use super::browser_summary::browser_summary;
use super::display_settings::show_tool_call_details;
use super::patch_summary::{summarize_apply_patch_input, summarize_unified_patch_input};
use super::summary_actions::{
    gmail_summary, initiative_summary, memory_summary, panel_summary, schedule_summary,
};
use super::summary_agents::{bg_summary, selfdev_summary, summarize_swarm_tool_action};
use super::summary_files::{agentgrep_summary, grep_summary, multiedit_summary, read_summary};
use super::truncation::{
    truncate_command_display, truncate_end_display, truncate_middle_display, truncate_path_display,
    truncate_query_display, truncate_url_display,
};
use crate::message::ToolCall;
use jcode_tui_tool_display::edit_render_name;

/// Extract a brief summary from a tool call input (file path, command, etc.)
pub(crate) fn get_tool_summary(tool: &ToolCall) -> String {
    get_tool_summary_with_budget(tool, 50, None)
}

/// Detail text for the live activity line while a tool is running. Prefers the
/// model-provided `intent` (display-only description of why the call is being
/// made) and appends the technical summary when it adds information.
pub(crate) fn get_tool_activity_detail(tool: &ToolCall) -> String {
    let summary = get_tool_summary(tool);
    let intent = tool
        .intent
        .as_deref()
        .or_else(|| tool.input.get("intent").and_then(|value| value.as_str()))
        .map(str::trim)
        .filter(|intent| !intent.is_empty());
    match intent {
        Some(intent) if show_tool_call_details() && !summary.is_empty() && summary != intent => {
            format!("{} · {}", intent, summary)
        }
        Some(intent) => intent.to_string(),
        None => summary,
    }
}

pub(in crate::tui::ui) fn get_tool_summary_with_budget(
    tool: &ToolCall,
    bash_max_chars: usize,
    max_width: Option<usize>,
) -> String {
    let bounded = |preferred: usize| max_width.unwrap_or(preferred);

    // While a tool call is still streaming, its arguments arrive as a separate
    // delta string and `input` stays `null` (or an empty object) until parsing
    // completes. Rendering field-specific placeholders like "action missing" in
    // that window produces flicker and log spam, so fall back to an empty
    // summary (the tool name is shown separately) until real arguments exist.
    if tool
        .input
        .as_object()
        .is_none_or(|object| object.is_empty())
    {
        return String::new();
    }

    match edit_render_name(&tool.name, &tool.input) {
        "bash" => tool
            .input
            .get("command")
            .and_then(|v| v.as_str())
            .map(|cmd| {
                let has_intent = tool
                    .intent
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|intent| !intent.is_empty());
                let cmd_budget = max_width
                    .map(|w| w.saturating_sub(2))
                    .unwrap_or(bash_max_chars)
                    .min(if has_intent { 28 } else { usize::MAX });
                format!("$ {}", truncate_command_display(cmd, cmd_budget))
            })
            .unwrap_or_default(),
        "read" => read_summary(tool, max_width),
        "write" | "edit" => tool
            .input
            .get("file_path")
            .and_then(|v| v.as_str())
            .map(|p| {
                max_width
                    .map(|w| truncate_path_display(p, w))
                    .unwrap_or_else(|| p.to_string())
            })
            .unwrap_or_default(),
        "multiedit" => multiedit_summary(tool, max_width),
        "glob" => tool
            .input
            .get("pattern")
            .and_then(|v| v.as_str())
            .map(|p| {
                let budget = bounded(40).saturating_sub(2);
                format!("'{}'", truncate_middle_display(p, budget))
            })
            .unwrap_or_default(),
        "grep" => grep_summary(tool, max_width),
        "agentgrep" => agentgrep_summary(tool, max_width),
        "ls" => tool
            .input
            .get("path")
            .and_then(|v| v.as_str())
            .map(|path| {
                max_width
                    .map(|w| truncate_path_display(path, w))
                    .unwrap_or_else(|| path.to_string())
            })
            .unwrap_or_else(|| ".".to_string()),
        "task" => {
            let desc = tool
                .input
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("task");
            let agent_type = tool
                .input
                .get("subagent_type")
                .and_then(|v| v.as_str())
                .unwrap_or("agent");
            let summary = format!("{} ({})", desc, agent_type);
            max_width
                .map(|w| truncate_end_display(summary.as_str(), w))
                .unwrap_or(summary)
        }
        "patch" => tool
            .input
            .get("patch_text")
            .and_then(|v| v.as_str())
            .map(summarize_unified_patch_input)
            .unwrap_or_default(),
        "apply_patch" => tool
            .input
            .get("patch_text")
            .and_then(|v| v.as_str())
            .map(summarize_apply_patch_input)
            .unwrap_or_default(),
        "webfetch" => tool
            .input
            .get("url")
            .and_then(|v| v.as_str())
            .map(|u| truncate_url_display(u, bounded(50)))
            .unwrap_or_default(),
        "websearch" => tool
            .input
            .get("query")
            .and_then(|v| v.as_str())
            .map(|q| {
                format!(
                    "'{}'",
                    truncate_query_display(q, bounded(40).saturating_sub(2))
                )
            })
            .unwrap_or_default(),
        "browser" => browser_summary(tool, max_width),
        "gmail" => gmail_summary(tool, max_width),
        "open" | "launch" => {
            let action = tool
                .input
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("open");
            let target = tool
                .input
                .get("target")
                .and_then(|v| v.as_str())
                .map(|t| {
                    let budget = bounded(40);
                    if t.contains("://") {
                        truncate_url_display(t, budget)
                    } else {
                        truncate_path_display(t, budget)
                    }
                })
                .unwrap_or_default();
            format!("{} {}", action, target).trim().to_string()
        }
        "mcp" => {
            let action = tool
                .input
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let server = tool
                .input
                .get("server")
                .or_else(|| tool.input.get("server_name"))
                .and_then(|v| v.as_str());
            if let Some(s) = server {
                format!("{} {}", action, s)
            } else {
                action.to_string()
            }
        }
        "todo" => {
            if let Some(count) = tool
                .input
                .get("todos")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
            {
                format!("{} items", count)
            } else {
                "todos".to_string()
            }
        }
        "skill" | "skill_manage" => {
            let action = tool
                .input
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("list");
            let name = tool
                .input
                .get("name")
                .or_else(|| tool.input.get("skill"))
                .and_then(|v| v.as_str());
            match name {
                Some(name) => format!("{} /{}", action, name),
                None => action.to_string(),
            }
        }
        "schedule" => schedule_summary(tool, max_width),
        "invalid" => {
            let target = tool
                .input
                .get("tool")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let error = tool
                .input
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match (target.is_empty(), error.is_empty()) {
                (false, false) => format!(
                    "{}: {}",
                    target,
                    truncate_end_display(error, bounded(40).saturating_sub(target.len() + 2))
                ),
                (false, true) => target.to_string(),
                _ => truncate_end_display(error, bounded(40)),
            }
        }
        "codesearch" => tool
            .input
            .get("query")
            .and_then(|v| v.as_str())
            .map(|q| {
                format!(
                    "'{}'",
                    truncate_query_display(q, bounded(40).saturating_sub(2))
                )
            })
            .unwrap_or_default(),
        "memory" => memory_summary(tool, max_width),
        "initiative" => initiative_summary(tool, max_width),
        "selfdev" => selfdev_summary(tool),
        "side_panel" | "panel" => panel_summary(tool, max_width),
        "swarm" => summarize_swarm_tool_action(tool, &bounded),
        "session_search" => tool
            .input
            .get("query")
            .and_then(|v| v.as_str())
            .map(|q| {
                format!(
                    "'{}'",
                    truncate_query_display(q, bounded(40).saturating_sub(2))
                )
            })
            .unwrap_or_default(),
        "conversation_search" => {
            if let Some(q) = tool.input.get("query").and_then(|v| v.as_str()) {
                format!(
                    "'{}'",
                    truncate_query_display(q, bounded(40).saturating_sub(2))
                )
            } else if tool
                .input
                .get("stats")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                "stats".to_string()
            } else {
                "history".to_string()
            }
        }
        "lsp" => {
            let op = tool
                .input
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("lsp");
            let file = tool
                .input
                .get("file_path")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let short_file = file.rsplit('/').next().unwrap_or(file);
            let line = tool.input.get("line").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("{} {}:{}", op, short_file, line)
        }
        "bg" => bg_summary(tool, max_width),
        "ask_user" => {
            let headers: Vec<&str> = tool
                .input
                .get("questions")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|q| q.get("header")?.as_str())
                .collect();
            let plural = if headers.len() == 1 { "" } else { "s" };
            let text = format!("{} question{plural}: {}", headers.len(), headers.join(", "));
            truncate_end_display(&text, bounded(50))
        }
        "batch" => {
            let count = tool
                .input
                .get("tool_calls")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            format!("{} calls", count)
        }
        "subagent" => {
            let desc = tool
                .input
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("task");
            let agent_type = tool
                .input
                .get("subagent_type")
                .and_then(|v| v.as_str())
                .unwrap_or("agent");
            format!("{} ({})", desc, agent_type)
        }
        "debug_socket" => {
            let cmd = tool
                .input
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("debug_socket");
            truncate_middle_display(cmd, bounded(40))
        }
        name if name.starts_with("mcp__") => tool
            .input
            .as_object()
            .and_then(|obj| obj.iter().find(|(_, v)| v.is_string()))
            .and_then(|(_, v)| v.as_str())
            .map(|s| truncate_middle_display(s, bounded(40)))
            .unwrap_or_default(),
        // Generic fallback: most action-shaped tools (ambient tools, future
        // additions) at least carry an "action" field. Showing it beats an
        // empty summary, which reads like the row failed to render.
        _ => tool
            .input
            .get("action")
            .and_then(|v| v.as_str())
            .map(|action| action.to_string())
            .unwrap_or_default(),
    }
}
