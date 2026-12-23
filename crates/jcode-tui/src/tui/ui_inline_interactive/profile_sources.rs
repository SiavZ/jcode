// Purpose: Render the source and scope lines of the agent profile picker.
// Invariants: Explanations wrap to the given width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/profile_sources.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// └── external: ratatui [runtime]
use super::super::dim_color;
use super::labels::display_width;
use crate::tui::color_support::rgb;
use jcode_tui_style::theme::warning_color;
use ratatui::prelude::*;

/// Profile options are a draft step of the existing picker, never model routes.
pub(in super::super) fn agent_profile_source_lines(
    picker: &crate::tui::InlineInteractiveState,
    available_rows: usize,
    width: usize,
) -> Vec<Line<'static>> {
    use crate::tui::PickerAction;
    let dim = Style::default().fg(dim_color());
    let accent = Style::default().fg(rgb(255, 213, 128));
    let Some(apply) = picker
        .entries
        .iter()
        .find(|entry| matches!(entry.action, PickerAction::AgentProfileApply(_)))
    else {
        return Vec::new();
    };
    let PickerAction::AgentProfileApply(name) = &apply.action else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let mut append = |text: &str, style| {
        lines.extend(
            profile_source_wrap(text, width)
                .into_iter()
                .map(|line| Line::from(Span::styled(line, style))),
        );
    };
    append(
        &format!("Instruction sources: {name} · this session only"),
        accent,
    );
    append(
        "Profile alone by default. Optional Jcode-loaded Markdown stays OFF unless selected.",
        dim,
    );
    append(
        "Base instructions, tool protocol, skills and runtime context remain.",
        dim,
    );
    if let Some(option) = apply.active_option() {
        if !option.provider.is_empty() {
            append(&option.provider, dim);
        }
        if !option.detail.is_empty() {
            append(&option.detail, Style::default().fg(warning_color()));
        }
    }
    let footer = "↑↓ navigate · Space toggle · Enter select/apply · Esc cancel · no global default";
    // Preserve room for the focused row and controls even on short terminals.
    lines.truncate(available_rows.saturating_sub(4));
    let sources = picker.entries.len().saturating_sub(2);
    let visible = available_rows.saturating_sub(lines.len() + 3).min(sources);
    let selected = picker.selected.min(picker.entries.len().saturating_sub(1));
    if visible > 0 {
        let start = selected
            .min(sources.saturating_sub(1))
            .saturating_sub(visible.saturating_sub(1))
            .min(sources.saturating_sub(visible));
        for (row, entry) in picker.entries.iter().enumerate().skip(start).take(visible) {
            let focused = row == selected;
            let style = if focused { accent } else { dim };
            let detail = if matches!(entry.action, PickerAction::AgentProfileSource(_)) {
                entry
                    .active_option()
                    .map(|option| format!(" · {}", option.detail))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            lines.push(Line::from(Span::styled(
                format!("{} {}{detail}", if focused { "▸" } else { " " }, entry.name),
                style,
            )));
        }
    }
    for (row, entry) in picker.entries.iter().enumerate().skip(sources) {
        if lines.len() >= available_rows {
            break;
        }
        lines.push(Line::from(Span::styled(
            format!("{} {}", if row == selected { "▸" } else { " " }, entry.name),
            if row == selected { accent } else { dim },
        )));
    }
    if lines.len() < available_rows {
        lines.push(Line::from(Span::styled(footer, dim.italic())));
    }
    lines
}

fn profile_source_wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if !line.is_empty() && display_width(&line) + 1 + display_width(word) > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            for ch in word.chars() {
                if display_width(&line) + unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0)
                    > width
                    && !line.is_empty()
                {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(ch);
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}
