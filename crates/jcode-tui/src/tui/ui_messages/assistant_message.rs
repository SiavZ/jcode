// Purpose: Render assistant markdown, embedded plan cards and reasoning blocks.
// Invariants: Wrap to the content width and leave centering of structured blocks to markdown.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/assistant_message.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// └── crates/jcode-tui/src/tui/ui_messages/plan_card.rs
use super::*;

/// Assistant message text.
///
/// Restored history fills `tool_calls` with the turn's tool names, while live
/// turns leave it empty. Those names are deliberately not rendered: the chat
/// already shows a full row per tool, and a summary line would only appear
/// after a reload.
pub(crate) fn render_assistant_message(
    msg: &DisplayMessage,
    width: u16,
    _diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    let centered = markdown::center_code_blocks();
    let wrap_width = centered_wrap_width(width, centered, 96);
    let mut lines = if let Some(segments) = split_plan_segments(&msg.content) {
        render_assistant_segments(&segments, width, wrap_width)
    } else {
        markdown::render_markdown_with_width(&msg.content, Some(wrap_width))
    };
    if centered {
        markdown::recenter_structured_blocks_for_display(&mut lines, width as usize);
    }
    lines
}

/// One piece of an assistant message that contains ```plan fenced blocks:
/// either ordinary markdown text or the inner markdown of a plan block.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AssistantSegment {
    Markdown(String),
    Plan(String),
}

/// Render a collapsed/collapsing reasoning trace ("current" mode). The content is
/// sentinel-wrapped dim+italic markup (reasoning lines and/or a `▸ thought for Xs`
/// summary), so it reuses the standard markdown path that styles those runs dim.
pub(crate) fn render_reasoning_message(
    msg: &DisplayMessage,
    width: u16,
    _diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    let centered = markdown::center_code_blocks();
    let wrap_width = centered_wrap_width(width, centered, 96);
    let mut lines = markdown::render_markdown_with_width(&msg.content, Some(wrap_width));
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}
