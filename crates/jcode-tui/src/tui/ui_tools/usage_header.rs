// Purpose: Build the first line of a tool row with its duration and token count.
// Invariants: Drop the timing and optional detail before the status and tool name. Never invent a missing duration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tools/usage_header.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── crates/jcode-tui-style/src/theme.rs
use crate::tui::ui::{dim_color, rgb, truncate_line_preserving_suffix_to_width};
use ratatui::prelude::*;

/// Older transcript entries can lack timing; never invent a duration for them.
fn tool_duration(seconds: Option<f32>, output: &str) -> Option<f32> {
    seconds
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .or_else(|| jcode_tui_messages::DisplayMessage::tool_duration_from_output(output))
}

fn duration_label(seconds: f32) -> String {
    crate::message::Message::format_duration((seconds as f64 * 1000.0).round() as u64)
}

/// Plain-text usage for memory card titles.
pub(in crate::tui::ui) fn tool_usage_label(
    tokens: &str,
    seconds: Option<f32>,
    output: &str,
) -> String {
    match tool_duration(seconds, output) {
        Some(seconds) => format!("{}, {tokens}", duration_label(seconds)),
        None => tokens.to_owned(),
    }
}

/// Keep timing and token usage together without allocating a combined label
/// and then splitting it apart to style the two values independently.
pub(in crate::tui::ui) fn tool_usage_suffix(
    tokens: String,
    token_color: Color,
    seconds: Option<f32>,
    output: &str,
) -> Line<'static> {
    let dim = Style::default().fg(dim_color());
    let separator = Span::styled(" · ", dim);
    let tokens = Span::styled(tokens, Style::default().fg(token_color));
    let Some(seconds) = tool_duration(seconds, output) else {
        return Line::from(vec![separator, tokens]);
    };
    let duration_color = if seconds >= 60.0 {
        rgb(224, 118, 118)
    } else if seconds >= 10.0 {
        rgb(214, 184, 92)
    } else {
        rgb(118, 118, 118)
    };
    Line::from(vec![
        separator,
        Span::styled(duration_label(seconds), Style::default().fg(duration_color)),
        Span::styled(", ", dim),
        tokens,
    ])
}

/// Tool rows start with a padded status span and the tool name. Timing and
/// usage should displace optional details, never the identity of the call.
pub(in crate::tui::ui) fn tool_header(
    prefix: &Line<'static>,
    suffix: &Line<'static>,
    width: usize,
) -> Line<'static> {
    let identity = prefix.spans.iter().take(2);
    let identity_width = identity.clone().map(Span::width).sum::<usize>();
    if width < identity_width {
        // Even a one-cell row can show the status instead of indent or `…`.
        let mut compact = Line::from(identity.cloned().collect::<Vec<_>>());
        if let Some(status) = compact.spans.first_mut() {
            status.content = status.content.trim_start().to_owned().into();
        }
        return jcode_tui_render::truncate_line_to_width(&compact, width);
    }

    let remaining = width - identity_width;
    let suffix = if suffix.width() <= remaining {
        suffix
    } else {
        &Line::default()
    };
    if remaining == suffix.width() {
        // No room for the ellipsis without losing the last cell of the name.
        return Line::from(identity.chain(&suffix.spans).cloned().collect::<Vec<_>>());
    }
    truncate_line_preserving_suffix_to_width(prefix, suffix, width)
}
