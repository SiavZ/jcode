// Purpose: Render the model and effort suggestions shown under the composer.
// Invariants: Only the visible filtered rows are measured and drawn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/model_suggestions.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/hints.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/profile_sources.rs
// └── external: ratatui [runtime]
use super::super::dim_color;
use super::hints::model_picker_top_hint;
use super::labels::{
    api_method_display, display_width, pad_left_display, picker_entry_display_name,
    picker_entry_pretty_name, picker_row_marker, route_detail_is_limited, route_method_display,
    route_provider_display, selected_route_notice_text,
};
use super::profile_sources::agent_profile_source_lines;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Rows the focused `/model` browser may use (the as-you-type preview keeps
/// the command-suggestion limit).
const MODEL_BROWSER_VISIBLE_LIMIT: usize = 16;

/// The reasoning-level step of `/model`: a header naming the model and route,
/// then one row per level.
fn model_effort_step_lines(
    picker: &crate::tui::InlineInteractiveState,
    step: &crate::tui::ModelEffortStep,
    available_rows: usize,
) -> Vec<Line<'static>> {
    let dim = Style::default().fg(dim_color());
    let accent = Style::default().fg(rgb(255, 213, 128));
    let mut lines = Vec::new();
    let mut header = vec![
        Span::styled(
            if step.save_default {
                "Default reasoning for "
            } else {
                "Reasoning for "
            },
            dim,
        ),
        Span::styled(picker_entry_pretty_name(&step.model), accent),
    ];
    if let Some(route) = step.model.active_option() {
        header.push(Span::styled(
            format!(
                "  via {} · {}",
                route_provider_display(&route.provider, &route.api_method),
                api_method_display(&route.api_method)
            ),
            dim,
        ));
    }
    lines.push(Line::from(header));
    let hint_rows = usize::from(available_rows > 2);
    let visible = available_rows
        .saturating_sub(1 + hint_rows)
        .min(picker.filtered.len());
    if visible == 0 {
        lines.truncate(available_rows);
        return lines;
    }
    let selected = picker.selected.min(picker.filtered.len() - 1);
    let start = selected.saturating_sub(visible - 1);
    for row in start..start + visible {
        let entry = &picker.entries[picker.filtered[row]];
        let style = if row == selected {
            accent
        } else {
            Style::default().fg(rgb(128, 203, 196))
        };
        let mut spans = vec![Span::styled(
            format!(
                "{} {}",
                picker_row_marker(row == selected, false, false),
                entry.name
            ),
            style,
        )];
        if entry.is_current {
            spans.push(Span::styled(" current", dim));
        }
        if entry.recommended {
            spans.push(Span::styled(" ★", dim));
        }
        lines.push(Line::from(spans));
    }
    if hint_rows > 0 {
        let confirm = if step.save_default {
            "Enter save default"
        } else {
            "Enter switch"
        };
        lines.push(Line::from(Span::styled(
            format!("↑↓ level · {confirm} · Esc back to models"),
            dim,
        )));
    }
    lines
}

/// Compact, borderless model choices for the command-suggestion surface.
/// Uses the existing picker state so filtering, routes and hotkeys are unchanged.
pub(in super::super) fn model_suggestion_lines(
    picker: &crate::tui::InlineInteractiveState,
    available_rows: usize,
) -> Vec<Line<'static>> {
    if available_rows == 0 {
        return Vec::new();
    }
    if picker.is_agent_profile_sources() {
        return agent_profile_source_lines(picker, available_rows, 120);
    }
    if let Some(step) = picker.effort_step.as_deref() {
        return model_effort_step_lines(picker, step, available_rows);
    }
    let dim = Style::default().fg(dim_color());
    // The focused browser (bare `/model` + Enter) owns typing, so show its
    // search box and provider scope above the list.
    let browsing = !picker.preview
        && picker
            .entries
            .iter()
            .any(|entry| matches!(entry.action, crate::tui::PickerAction::Model));
    let mut search_line = None;
    if browsing {
        let (_, search) = crate::tui::app::split_model_picker_filter(&picker.filter);
        let provider = crate::tui::app::model_picker_active_provider(picker)
            .unwrap_or_else(|| "all providers".to_string());
        let accent = Style::default().fg(rgb(255, 213, 128));
        let mut spans = vec![
            Span::styled("Search: ", dim),
            Span::styled(format!("{search}▏"), accent),
            Span::styled("  Provider: ", dim),
            Span::styled(provider, accent),
            Span::styled(
                format!("  ({}/{})", picker.filtered.len(), picker.entries.len()),
                dim,
            ),
        ];
        if search.is_empty() {
            spans.insert(1, Span::styled("type to filter ", dim.italic()));
        }
        search_line = Some(Line::from(spans));
    }
    let search_rows = usize::from(search_line.is_some() && available_rows > 1);
    let available_rows = available_rows - search_rows;
    if picker.filtered.is_empty() {
        let message = if picker.is_loading_model_picker() {
            "Loading models…".to_string()
        } else if picker.filter.is_empty() {
            "No matching models".to_string()
        } else {
            format!("No matching models for {}", picker.filter)
        };
        let mut lines: Vec<Line<'static>> = search_line.into_iter().take(search_rows).collect();
        lines.push(Line::from(Span::styled(message, dim)));
        if browsing && available_rows > 1 {
            lines.push(Line::from(Span::styled(
                "Backspace edit search · Ctrl+P next provider · Esc clear",
                dim,
            )));
        }
        return lines;
    }
    let selected = picker.selected.min(picker.filtered.len() - 1);
    let selected_entry = &picker.entries[picker.filtered[selected]];
    let notice = selected_route_notice_text(picker, selected_entry.active_option());
    let hint = model_picker_top_hint(picker);
    let hint_rows = usize::from(available_rows > 1);
    let notice_rows = usize::from(notice.is_some() && available_rows > hint_rows + 1);
    let visible_limit =
        if browsing || matches!(selected_entry.action, crate::tui::PickerAction::Model) {
            MODEL_BROWSER_VISIBLE_LIMIT
        } else {
            crate::tui::app::COMMAND_SUGGESTION_VISIBLE_LIMIT
        };
    let visible = visible_limit
        .min(available_rows - hint_rows - notice_rows)
        .min(picker.filtered.len());
    let start = selected.saturating_sub(visible - 1);
    // Measure the visible rows, not the whole catalog: offscreen long names
    // should not push the provider and method out of the suggestion surface.
    let mut model_width = 0;
    let mut provider_width = 0;
    for &index in &picker.filtered[start..start + visible] {
        let entry = &picker.entries[index];
        model_width = model_width.max(
            display_width(&picker_entry_display_name(entry))
                + if entry.is_current {
                    " current".len()
                } else {
                    0
                },
        );
        if let Some(route) = entry.active_option() {
            provider_width = provider_width.max(display_width(&route_provider_display(
                &route.provider,
                &route.api_method,
            )));
        }
    }
    let mut lines = Vec::new();
    if search_rows > 0
        && let Some(line) = search_line
    {
        lines.push(line);
    }
    for row in start..start + visible {
        let entry = &picker.entries[picker.filtered[row]];
        let route = entry.active_option();
        let unavailable = route.is_some_and(|r| !r.available);
        let limited = route.is_some_and(|r| route_detail_is_limited(&r.detail));
        let style = if row == selected {
            Style::default().fg(rgb(255, 213, 128))
        } else {
            Style::default().fg(rgb(128, 203, 196))
        };
        let mut spans = vec![Span::styled(
            format!(
                "{} {}",
                picker_row_marker(row == selected, unavailable, limited),
                picker_entry_display_name(entry)
            ),
            style,
        )];
        if entry.is_current {
            spans.push(Span::styled(" current", dim));
        }
        if let Some(route) = route {
            let route_style = if row == selected { style } else { dim };
            let name_width = display_width(&picker_entry_display_name(entry))
                + if entry.is_current {
                    " current".len()
                } else {
                    0
                };
            spans.push(Span::raw(" ".repeat(model_width - name_width)));
            spans.push(Span::styled(
                format!(
                    "  {}",
                    pad_left_display(
                        &route_provider_display(&route.provider, &route.api_method),
                        provider_width,
                    )
                ),
                if row == selected && !picker.preview && picker.column == 1 {
                    route_style.bold().underlined()
                } else {
                    route_style
                },
            ));
            spans.push(Span::styled(" · ", dim));
            spans.push(Span::styled(
                route_method_display(route),
                if row == selected && !picker.preview && picker.column == 2 {
                    route_style.bold().underlined()
                } else {
                    route_style
                },
            ));
        }
        if row == start && start > 0 {
            spans.push(Span::styled(format!("  ↑{start}"), dim));
        }
        if row + 1 == start + visible && row + 1 < picker.filtered.len() {
            spans.push(Span::styled(
                format!("  +{} more", picker.filtered.len() - row - 1),
                dim,
            ));
        }
        lines.push(Line::from(spans));
    }
    if notice_rows > 0 {
        lines.push(Line::from(Span::styled(notice.unwrap().0, dim)));
    }
    if hint_rows > 0 {
        let filter = if !browsing && !picker.preview && !picker.filter.is_empty() {
            format!("Filter: {} · ", picker.filter)
        } else {
            String::new()
        };
        let navigation = if !picker.preview && picker.column > 0 {
            "↑↓ route · ←→ column · Enter select · Esc cancel"
        } else if browsing {
            "↑↓ scroll · type to search · Ctrl+P provider · Enter select · Esc"
        } else if picker.preview
            && picker
                .entries
                .iter()
                .any(|entry| matches!(entry.action, crate::tui::PickerAction::Model))
        {
            "↑↓ choose · Enter select · Ctrl+P provider · Esc cancel"
        } else {
            "↑↓ choose · Enter select · Esc cancel"
        };
        let shortcuts = hint
            .map(|hint| format!(" ·{}", hint.trim_start_matches(" keys:")))
            .unwrap_or_default();
        lines.push(Line::from(Span::styled(
            format!("{filter}{navigation}{shortcuts}"),
            dim,
        )));
    }
    lines
}
