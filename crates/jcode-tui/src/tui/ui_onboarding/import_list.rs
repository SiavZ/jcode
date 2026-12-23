// Purpose: Build the summary and the two-column list of logins that can be imported.
// Invariants: Selection and import state come from the caller and are only displayed.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_onboarding/import_list.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
use super::super::dim_color;
use super::welcome_accent;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

/// Render the read-only detected-login list for the import summary screen: one
/// dim checkmarked row per detected login. No cursor, no columns - the user is
/// just being shown what we found before they hit Continue.
pub(super) fn import_summary_lines(prompt: &crate::tui::LoginImportPrompt) -> Vec<Line<'static>> {
    let check_style = Style::default()
        .fg(rgb(126, 211, 159))
        .add_modifier(Modifier::BOLD);
    // Pad every row to the widest so the centered block is left-aligned.
    use unicode_width::UnicodeWidthStr;
    let row_width = |row: &crate::tui::LoginImportRow| {
        2 + row.provider_summary.width() + 3 + row.source_name.width()
    };
    let block_width = prompt.rows.iter().map(row_width).max().unwrap_or(0);
    prompt
        .rows
        .iter()
        .map(|row| {
            Line::from(vec![
                Span::styled("✓ ", check_style),
                Span::styled(
                    row.provider_summary.clone(),
                    Style::default().fg(rgb(210, 210, 210)),
                ),
                Span::styled(
                    format!(" ({})", row.source_name),
                    Style::default().fg(dim_color()),
                ),
                Span::raw(" ".repeat(block_width - row_width(row))),
            ])
            .alignment(Alignment::Center)
        })
        .collect()
}

/// Render the import screen body: a "Yes / No" header row, then one row per
/// detected login. Each login has a circle under the Yes column and a circle
/// under the No column; the *filled* circle is the current choice. Every login
/// defaults to "Yes" (import), so the pre-selected state is obvious: the Yes
/// column is already filled. The cursor row is marked with a `>` gutter, and
/// Left/Right move the choice between Yes and No.
///
/// The header, circles, and gutter are interactive-widget glyphs, not
/// load-bearing prose: the surrounding ASCII copy ("We found N existing
/// logins", "Imports all checked in Ns") already conveys state in plain text.
pub(super) fn import_two_column_lines(
    prompt: &crate::tui::LoginImportPrompt,
) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();

    // Left column width: the widest "<cursor>Provider (source)" entry, so the
    // Yes/No circle columns line up cleanly. The 2-cell cursor gutter is
    // included so the columns do not shift when the cursor moves.
    let left_width = prompt
        .rows
        .iter()
        .map(|r| 2 + r.provider_summary.chars().count() + 2 + r.source_name.chars().count() + 1)
        .max()
        .unwrap_or(0)
        .max(12);

    // Fixed-width Yes/No columns so the header labels sit directly above the
    // circles. Each column is `COL_W` cells with the glyph centered; a small gap
    // separates the two columns.
    const COL_W: usize = 5;
    const GAP: &str = "  ";
    let center_cell = |s: &str| {
        let len = s.chars().count();
        let total = COL_W.saturating_sub(len);
        let left = total / 2;
        let right = total - left;
        format!("{}{}{}", " ".repeat(left), s, " ".repeat(right))
    };

    let yes_color = rgb(126, 211, 159);
    let filled = Style::default().fg(yes_color).add_modifier(Modifier::BOLD);
    let empty = Style::default().fg(dim_color());
    let header_style = Style::default()
        .fg(dim_color())
        .add_modifier(Modifier::BOLD);

    // Header row: blank under the provider column, then "Yes" and "No" labels
    // centered over their circle columns.
    out.push(
        Line::from(vec![
            Span::raw(" ".repeat(left_width)),
            Span::styled(center_cell("Yes"), header_style),
            Span::raw(GAP),
            Span::styled(center_cell("No"), header_style),
        ])
        .alignment(Alignment::Center),
    );

    for (i, row) in prompt.rows.iter().enumerate() {
        // While the Continue pill is focused, no login row shows the `>` gutter.
        let is_cursor = !prompt.continue_focused && i == prompt.cursor;
        // A `> ` gutter marks the row the arrow keys act on.
        let cursor_marker = if is_cursor { "> " } else { "  " };
        let cursor_style = Style::default().fg(welcome_accent());
        let label_style = if row.checked {
            Style::default().fg(rgb(210, 210, 210))
        } else {
            Style::default().fg(dim_color())
        };

        // Compose the left cell, then pad it out to left_width so the circle
        // columns align regardless of provider/source length.
        let left_text = format!(
            "{}{} ({})",
            cursor_marker, row.provider_summary, row.source_name
        );
        let pad = left_width.saturating_sub(left_text.chars().count());

        // Filled circle marks the chosen column; the other is a hollow outline.
        let (yes_glyph, yes_style, no_glyph, no_style) = if row.checked {
            ("●", filled, "○", empty)
        } else {
            ("○", empty, "●", filled)
        };

        let spans: Vec<Span<'static>> = vec![
            Span::styled(cursor_marker, cursor_style),
            Span::styled(row.provider_summary.clone(), label_style),
            Span::styled(
                format!(" ({})", row.source_name),
                Style::default().fg(dim_color()),
            ),
            Span::raw(" ".repeat(pad)),
            Span::styled(center_cell(yes_glyph), yes_style),
            Span::raw(GAP),
            Span::styled(center_cell(no_glyph), no_style),
        ];
        out.push(Line::from(spans).alignment(Alignment::Center));
    }

    out
}
