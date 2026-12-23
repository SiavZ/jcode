// Purpose: Resolve image sources, tool labels and prompt anchors and summarize recent tool calls.
// Invariants: Require the full synthetic label envelope and return bounded summaries in chronological order.
// Outbound module/file tree:
// crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// └── crates/jcode-session-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/render/final_text_original.rs
// ├── crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/src/session/render/image_context_original.rs
// ├── crates/jcode-base/src/session/render/user_input.rs
// ├── crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// └── crates/jcode-tui/src/tui/ui_inline_image/anchor_buckets.rs
use super::*;

pub(super) fn image_source_for_message(role: Role, tool: Option<&ToolCall>) -> RenderedImageSource {
    if let Some(tool) = tool {
        return RenderedImageSource::ToolResult {
            tool_name: tool.name.clone(),
        };
    }

    match role {
        Role::User => RenderedImageSource::UserInput,
        Role::Assistant => RenderedImageSource::Other {
            role: "assistant".to_string(),
        },
    }
}

pub(super) fn image_anchor_for_message(
    rendered_role: &str,
    tool: Option<&ToolCall>,
    user_prompt_ordinal: usize,
) -> Option<RenderedImageAnchor> {
    if let Some(tool) = tool {
        return Some(RenderedImageAnchor::ToolCall {
            id: tool.id.clone(),
        });
    }
    if matches!(rendered_role, "user" | "jarvis_user") {
        return Some(RenderedImageAnchor::UserPrompt {
            ordinal: user_prompt_ordinal,
        });
    }
    None
}

pub(super) fn fallback_image_label_for_tool(tool: &ToolCall) -> Option<String> {
    tool.input
        .get("file_path")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(super) fn parse_attached_image_label(text: &str) -> Option<String> {
    let prefix = "[Attached image associated with the preceding tool result: ";
    let suffix = "]";
    text.trim()
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// True when `text` is exactly an attached-image label message (the synthetic
/// "[Attached image associated with the preceding tool result: ...]" text that
/// follows tool-result images). UIs use this to keep user-prompt ordinals
/// consistent between live transcripts (which never show these) and rendered
/// history (which does).
pub fn is_attached_image_label_text(text: &str) -> bool {
    parse_attached_image_label(text).is_some()
}

pub fn summarize_tool_calls(
    session: &Session,
    limit: usize,
) -> Vec<crate::protocol::ToolCallSummary> {
    let mut calls: Vec<crate::protocol::ToolCallSummary> = Vec::new();

    for msg in session.messages.iter().rev() {
        if calls.len() >= limit {
            break;
        }

        let text_summary = msg
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(text.as_str()),
                ContentBlock::OpenAICompaction { .. } => Some("[OpenAI native compaction]"),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");

        for block in &msg.content {
            if calls.len() >= limit {
                break;
            }

            if let ContentBlock::ToolUse { name, input, .. } = block {
                let fallback = input.to_string();
                let brief = if text_summary.trim().is_empty() {
                    crate::util::truncate_str(&fallback, 200).to_string()
                } else {
                    crate::util::truncate_str(&text_summary, 200).to_string()
                };
                calls.push(crate::protocol::ToolCallSummary {
                    tool_name: name.clone(),
                    brief_output: brief,
                    timestamp_secs: msg.timestamp.map(|ts| ts.timestamp().max(0) as u64),
                });
            }
        }
    }

    calls.reverse();
    calls
}
