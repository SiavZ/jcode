// Purpose: Build the header and entry rows of the inline picker with match highlights and state markers.
// Invariants: Each entry produces one row that follows the shared column widths.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/picker_rows.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/inline_picker/schema.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/account_entries.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
// ├── crates/jcode-tui/src/tui/ui_inline_interactive/picker_columns.rs
// └── external: ratatui [runtime]
use super::super::{accent_color, dim_color};
use super::account_entries::{
    account_inline_interactive_state_label, account_picker_entry_title, account_priority_color,
};
use super::labels::{
    fuzzy_match_positions, pad_left_display, picker_entry_display_name, picker_row_marker,
    route_detail_display_text, route_detail_is_limited, route_method_display,
    route_provider_display, truncate_display,
};
use super::picker_columns::PickerColumns;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Spans of the picker header row: column labels, filter, counts and shortcuts.
pub(super) fn picker_header_spans(
    picker: &crate::tui::InlineInteractiveState,
    columns: &PickerColumns,
    count_str: &str,
) -> Vec<Span<'static>> {
    let col = picker.column;
    let is_preview = picker.preview;
    let is_account_picker = picker.uses_compact_navigation();
    let col_focus_style = Style::default().fg(accent_color()).bold();
    let col_dim_style = Style::default().fg(dim_color());
    let PickerColumns {
        marker_width,
        provider_width,
        via_width,
        model_width,
        account_title_width,
        account_state_width,
        ..
    } = *columns;

    let (col_labels, col_logical) = picker.header_layout(is_preview);
    let col_widths: [usize; 3] = if is_account_picker {
        [account_title_width, account_state_width, 0]
    } else if is_preview {
        [provider_width, model_width, via_width]
    } else {
        [model_width, provider_width, via_width]
    };

    let mut header_spans: Vec<Span<'static>> = Vec::new();

    let first_label = col_labels[0];
    let first_w = marker_width + col_widths[0];
    let first_style = if col_logical[0] == col {
        col_focus_style
    } else {
        col_dim_style
    };
    header_spans.push(Span::styled(
        format!(" {:<w$}", first_label, w = first_w.saturating_sub(1)),
        first_style,
    ));

    let second_label = col_labels[1];
    let second_w = col_widths[1];
    let second_style = if col_logical[1] == col {
        col_focus_style
    } else {
        col_dim_style
    };
    header_spans.push(Span::styled(
        if is_preview {
            format!(" {:<w$}", second_label, w = second_w.saturating_sub(1))
        } else {
            format!("{:<w$}", second_label, w = second_w)
        },
        second_style,
    ));

    if !is_account_picker {
        let third_label = col_labels[2];
        let third_style = if col_logical[2] == col {
            col_focus_style
        } else {
            col_dim_style
        };
        header_spans.push(Span::styled(format!(" {}", third_label), third_style));
    }

    let mut meta_parts = String::new();
    if !picker.filter.is_empty() {
        meta_parts.push_str(&format!("  \"{}\"", picker.filter));
    }
    meta_parts.push_str(count_str);
    header_spans.push(Span::styled(meta_parts, Style::default().fg(dim_color())));

    if is_preview {
        header_spans.push(Span::styled(
            picker.preview_submit_hint(),
            Style::default().fg(rgb(60, 60, 80)).italic(),
        ));
    } else {
        header_spans.push(Span::styled(
            picker.active_submit_hint(),
            Style::default().fg(rgb(60, 60, 80)),
        ));
        if picker.shows_default_shortcut_hint() {
            header_spans.push(Span::styled(
                "  Ctrl-O=set default",
                Style::default().fg(rgb(60, 60, 80)).italic(),
            ));
        }
    }
    header_spans
}

/// State shared by every cell of one picker row.
struct PickerRow<'a> {
    entry: &'a crate::tui::PickerEntry,
    is_row_selected: bool,
    unavailable: bool,
    account_action_color: Option<Color>,
    primary_style: Style,
}

/// Render one entry of the bordered picker table.
pub(super) fn picker_row_line(
    picker: &crate::tui::InlineInteractiveState,
    entry: &crate::tui::PickerEntry,
    is_row_selected: bool,
    columns: &PickerColumns,
) -> Line<'static> {
    let col = picker.column;
    let is_account_picker = picker.uses_compact_navigation();
    let route = entry.active_option();
    let unavailable = route.map(|r| !r.available).unwrap_or(true);

    let limited = route
        .map(|r| r.available && route_detail_is_limited(&r.detail))
        .unwrap_or(false);
    let marker = picker_row_marker(is_row_selected, unavailable, limited);

    let mut spans: Vec<Span<'static>> = Vec::new();
    spans.push(Span::styled(
        format!(" {} ", marker),
        if unavailable {
            Style::default().fg(rgb(180, 120, 120)).bold()
        } else if is_row_selected {
            Style::default().fg(Color::White).bold()
        } else {
            Style::default().fg(dim_color())
        },
    ));
    let account_action_color = match &entry.action {
        crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Add { .. }) => {
            Some(rgb(140, 220, 170))
        }
        crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace { .. }) => {
            Some(rgb(240, 200, 120))
        }
        crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::OpenCenter {
            ..
        }) => Some(rgb(150, 190, 255)),
        _ => None,
    };
    let mut primary_style = if unavailable {
        Style::default().fg(rgb(80, 80, 80))
    } else if is_row_selected && col == 0 {
        Style::default().fg(Color::White).bg(rgb(60, 60, 80)).bold()
    } else if let Some(color) = account_action_color {
        Style::default().fg(color).bold()
    } else if entry.is_current {
        Style::default().fg(accent_color())
    } else if entry.is_favorite {
        Style::default().fg(rgb(255, 160, 210)).bold()
    } else if entry.recommended {
        Style::default().fg(rgb(255, 220, 120))
    } else if entry.old {
        Style::default().fg(rgb(120, 120, 130))
    } else {
        Style::default().fg(rgb(200, 200, 220))
    };

    if is_account_picker
        && !is_row_selected
        && let Some(priority) = entry.account_priority()
        && let Some(base) = primary_style.fg
    {
        primary_style = primary_style.fg(account_priority_color(
            base,
            priority,
            picker
                .filtered
                .iter()
                .filter_map(|&index| picker.entries[index].account_priority()),
        ));
    }

    let row = PickerRow {
        entry,
        is_row_selected,
        unavailable,
        account_action_color,
        primary_style,
    };
    if is_account_picker {
        push_account_cells(&mut spans, picker, &row, columns);
    } else {
        push_model_cells(&mut spans, picker, &row, columns);
    }
    Line::from(spans)
}

/// Account rows: account title and state, then route detail when it fits.
fn push_account_cells(
    spans: &mut Vec<Span<'static>>,
    picker: &crate::tui::InlineInteractiveState,
    row: &PickerRow<'_>,
    columns: &PickerColumns,
) {
    let PickerRow {
        entry,
        is_row_selected,
        unavailable,
        account_action_color,
        primary_style,
    } = *row;
    let PickerColumns {
        account_title_width,
        account_state_width,
        detail_width,
        show_account_provider_badge,
        ..
    } = *columns;
    let route = entry.active_option();
    let (title_text, title_prefix_chars) =
        account_picker_entry_title(entry, show_account_provider_badge);
    let padded_title = pad_left_display(title_text.as_str(), account_title_width);
    let state_label = account_inline_interactive_state_label(entry);
    let state_display = format!(
        " {}",
        pad_left_display(state_label, account_state_width.saturating_sub(1))
    );
    let match_positions = if !picker.filter.is_empty() {
        fuzzy_match_positions(&picker.filter, &entry.name)
            .into_iter()
            .map(|p| p + title_prefix_chars)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let title_spans: Vec<Span<'static>> = if match_positions.is_empty() || unavailable {
        vec![Span::styled(padded_title, primary_style)]
    } else {
        let title_chars: Vec<char> = padded_title.chars().collect();
        let highlight_style = primary_style.underlined();
        let mut result = Vec::new();
        let mut run_start = 0;
        let mut is_match_run = !title_chars.is_empty() && match_positions.contains(&0);
        for ci in 1..=title_chars.len() {
            let cur_is_match = ci < title_chars.len() && match_positions.contains(&ci);
            if cur_is_match != is_match_run || ci == title_chars.len() {
                let chunk: String = title_chars[run_start..ci].iter().collect();
                result.push(Span::styled(
                    chunk,
                    if is_match_run {
                        highlight_style
                    } else {
                        primary_style
                    },
                ));
                run_start = ci;
                is_match_run = cur_is_match;
            }
        }
        result
    };

    let state_style = if unavailable {
        Style::default().fg(rgb(80, 80, 80))
    } else if is_row_selected {
        Style::default().fg(Color::White).bg(rgb(60, 60, 80)).bold()
    } else if entry.is_current {
        Style::default().fg(accent_color()).bold()
    } else if let Some(color) = account_action_color {
        Style::default().fg(color)
    } else {
        Style::default().fg(dim_color())
    };

    spans.extend(title_spans);
    spans.push(Span::styled(state_display, state_style));
    if let Some(route) = route
        && let Some(detail_text) = route_detail_display_text(&route.detail, unavailable)
        && detail_width > 0
    {
        spans.push(Span::styled(
            format!("  {}", truncate_display(detail_text.as_str(), detail_width)),
            if unavailable {
                Style::default().fg(rgb(180, 120, 120)).italic()
            } else {
                Style::default().fg(dim_color())
            },
        ));
    }
}

/// Model, usage and generic rows: name, provider and method columns.
fn push_model_cells(
    spans: &mut Vec<Span<'static>>,
    picker: &crate::tui::InlineInteractiveState,
    row: &PickerRow<'_>,
    columns: &PickerColumns,
) {
    let PickerRow {
        entry,
        is_row_selected,
        unavailable,
        primary_style,
        ..
    } = *row;
    let PickerColumns {
        provider_width,
        via_width,
        model_width,
        detail_width,
        ..
    } = *columns;
    let col = picker.column;
    let is_preview = picker.preview;
    let is_usage_picker = picker.kind == crate::tui::PickerKind::Usage;
    let route = entry.active_option();
    let display_name = picker_entry_display_name(entry);
    let padded_model = if is_preview {
        format!(
            " {}",
            pad_left_display(display_name.as_str(), model_width.saturating_sub(1))
        )
    } else {
        pad_left_display(display_name.as_str(), model_width)
    };

    let match_positions = if !picker.filter.is_empty() {
        let raw = fuzzy_match_positions(&picker.filter, display_name.as_str());
        if is_preview && !raw.is_empty() {
            // Account for the single leading space in the preview model column.
            raw.into_iter().map(|p| p + 1).collect()
        } else {
            raw
        }
    } else {
        Vec::new()
    };
    let model_spans: Vec<Span> = if match_positions.is_empty() || unavailable {
        vec![Span::styled(padded_model, primary_style)]
    } else {
        let model_chars: Vec<char> = padded_model.chars().collect();
        let highlight_style = primary_style.underlined();
        let mut result = Vec::new();
        let mut run_start = 0;
        let mut is_match_run = !model_chars.is_empty() && match_positions.contains(&0);
        for ci in 1..=model_chars.len() {
            let cur_is_match = ci < model_chars.len() && match_positions.contains(&ci);
            if cur_is_match != is_match_run || ci == model_chars.len() {
                let chunk: String = model_chars[run_start..ci].iter().collect();
                result.push(Span::styled(
                    chunk,
                    if is_match_run {
                        highlight_style
                    } else {
                        primary_style
                    },
                ));
                run_start = ci;
                is_match_run = cur_is_match;
            }
        }
        result
    };

    let route_count = entry.option_count();
    let provider_raw = route
        .map(|r| route_provider_display(&r.provider, &r.api_method))
        .unwrap_or_else(|| "-".to_string());
    let provider_label = if col == 0 && route_count > 1 {
        format!("{} ({})", provider_raw, route_count)
    } else {
        provider_raw
    };
    let pw = provider_width.saturating_sub(1);
    let provider_display = format!(" {}", pad_left_display(provider_label.as_str(), pw));
    let provider_style = if unavailable {
        Style::default().fg(rgb(80, 80, 80))
    } else if is_row_selected && col == 1 {
        Style::default().fg(Color::White).bg(rgb(60, 60, 80)).bold()
    } else {
        Style::default().fg(rgb(140, 180, 255))
    };

    let via_raw = route
        .map(route_method_display)
        .unwrap_or_else(|| "-".to_string());
    let vw = via_width.saturating_sub(1);
    let via_display = format!(" {}", pad_left_display(via_raw.as_str(), vw));
    let via_style = if unavailable {
        Style::default().fg(rgb(80, 80, 80))
    } else if is_row_selected && col == 2 {
        Style::default().fg(Color::White).bg(rgb(60, 60, 80)).bold()
    } else if is_usage_picker {
        Style::default().fg(rgb(196, 170, 255))
    } else {
        Style::default().fg(rgb(220, 190, 120))
    };

    if is_preview {
        spans.push(Span::styled(provider_display, provider_style));
        spans.extend(model_spans);
        spans.push(Span::styled(via_display, via_style));
    } else {
        spans.extend(model_spans);
        spans.push(Span::styled(provider_display, provider_style));
        spans.push(Span::styled(via_display, via_style));
    }

    if let Some(route) = route
        && let Some(detail_text) = route_detail_display_text(&route.detail, unavailable)
        && detail_width > 0
    {
        spans.push(Span::styled(
            format!("  {}", truncate_display(detail_text.as_str(), detail_width)),
            if unavailable {
                Style::default().fg(rgb(180, 120, 120)).italic()
            } else {
                Style::default().fg(dim_color())
            },
        ));
    }
}
