// Purpose: Decide if an edit has an inline diff and render its header and expanded rows.
// Invariants: Rows fit the given width in terminal cells and expand tabs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// └── crates/jcode-tui/src/tui/ui_tools.rs
use super::*;

pub(super) const MAX_INLINE_DIFF_LINES: usize = 12;

pub(super) fn edit_tool_inline_diff_lines(
    tc: &ToolCall,
    content: &str,
) -> Option<Vec<ParsedDiffLine>> {
    let from_content = collect_diff_lines(content);
    let mut change_lines = if !from_content.is_empty() {
        from_content
    } else {
        generate_diff_lines_from_tool_input(tc)
    };
    for line in &mut change_lines {
        line.content = expand_tabs(&line.content);
    }
    (!change_lines.is_empty()).then_some(change_lines)
}

pub(in crate::tui::ui) fn edit_tool_has_inline_diff(tc: &ToolCall, content: &str) -> bool {
    edit_tool_inline_diff_lines(tc, content).is_some()
}

pub(in crate::tui::ui) fn edit_tool_inline_diff_is_expandable(
    tc: &ToolCall,
    content: &str,
    width: u16,
) -> bool {
    let Some(change_lines) = edit_tool_inline_diff_lines(tc, content) else {
        return false;
    };
    if change_lines.len() > MAX_INLINE_DIFF_LINES {
        return true;
    }

    // Rows are cut at the centered block, not at the terminal edge.
    let block_width = if markdown::center_code_blocks() {
        super::centered_content_block_width(width, 96)
    } else {
        width as usize
    };
    change_lines.iter().any(|line| {
        let border_prefix_width = unicode_width::UnicodeWidthStr::width("│ ")
            + unicode_width::UnicodeWidthStr::width(line.prefix.as_str());
        let max_content_width = block_width.saturating_sub(border_prefix_width + 1);
        max_content_width > 1
            && unicode_width::UnicodeWidthStr::width(line.content.as_str()) > max_content_width
    })
}

/// The terminal buffer drops tabs. Expand them in source columns, independent of the gutter.
fn expand_tabs(text: &str) -> String {
    let mut column = 0usize;
    let mut source = String::new();
    for ch in text.chars() {
        if ch == '\t' {
            let spaces = 4 - column % 4;
            source.push_str(&" ".repeat(spaces));
            column += spaces;
        } else {
            source.push(ch);
            column += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        }
    }
    source
}

/// Fit diff chrome to one row, preserving the filename before path prefixes.
pub(super) fn inline_diff_header(
    prefix: &str,
    counts: Option<(usize, usize)>,
    file_path: Option<&str>,
    width: usize,
) -> Line<'static> {
    let dim = Style::default().fg(dim_color());
    let mut header = vec![Span::styled(format!("{prefix} diff"), dim)];
    if let Some((additions, deletions)) =
        counts.filter(|&(additions, deletions)| additions > 0 || deletions > 0)
    {
        header.extend([
            Span::styled(" · ", dim),
            Span::styled(
                format!("+{additions}"),
                Style::default().fg(diff_add_color()),
            ),
            Span::styled(" ", dim),
            Span::styled(
                format!("-{deletions}"),
                Style::default().fg(diff_del_color()),
            ),
        ]);
    }
    let mut header = Line::from(header);
    if let Some(path) = file_path {
        let path_width = width.saturating_sub(header.width().saturating_add(3));
        if path_width > 0 {
            header.spans.push(Span::styled(
                format!(" · {}", tools_ui::truncate_path_display(path, path_width)),
                dim,
            ));
        }
    }
    super::truncate_line_with_ellipsis_to_width(&header, width)
        .alignment(ratatui::layout::Alignment::Left)
}

/// Keep expanded source lines inside their frame. Wrap the styled source, not
/// the gutter, so continuation rows cannot masquerade as another changed line.
pub(super) fn expanded_diff_row(
    line: &ParsedDiffLine,
    file_ext: Option<&str>,
    number_width: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let dim = Style::default().fg(dim_color());
    let color = if line.kind == DiffLineKind::Add {
        diff_add_color()
    } else {
        diff_del_color()
    };
    let sign = if line.kind == DiffLineKind::Add {
        "+"
    } else {
        "-"
    };
    let number = line.prefix.trim().trim_end_matches(['+', '-']);
    let gutter = vec![
        Span::styled(format!("│ {number:>number_width$} "), dim),
        Span::styled(format!("{sign} "), Style::default().fg(color)),
    ];
    let gutter_width = number_width + 5;
    // Leave room for a wide source character even on very narrow terminals.
    if width < gutter_width + 2 {
        return vec![super::truncate_line_with_ellipsis_to_width(
            &Line::from(gutter),
            width,
        )];
    }
    let content_width = width - gutter_width;
    let mut rows = Vec::new();
    let mut spans = gutter;
    let mut used = 0;
    for span in markdown::highlight_line(&expand_tabs(&line.content), file_ext) {
        let span = tint_span_with_diff_color(span, color);
        let mut text = String::new();
        for ch in span.content.chars() {
            let cells = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + cells > content_width {
                if !text.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut text), span.style));
                }
                rows.push(Line::from(std::mem::take(&mut spans)).alignment(Alignment::Left));
                spans.push(Span::styled(format!("│ {:>number_width$} ↪ ", ""), dim));
                used = 0;
            }
            text.push(ch);
            used += cells;
        }
        if !text.is_empty() {
            spans.push(Span::styled(text, span.style));
        }
    }
    rows.push(Line::from(spans).alignment(Alignment::Left));
    rows
}
