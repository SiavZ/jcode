// Purpose: Wrap plain reports and raw agentgrep output.
// Invariants: Keep indentation and newlines and cap the size of raw search output.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/plain_output.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// └── crates/jcode-tui-style/src/theme.rs
use super::*;

/// Wrap plaintext content into lines without any markdown interpretation.
///
/// System messages are status/notice text and must render verbatim (no bold,
/// headings, list bullets, code fences, etc.). This word-wraps on whitespace
/// and hard-splits tokens that are wider than `wrap_width`, preserving the
/// author's own line breaks and leading indentation. Wrapped continuation
/// lines are hang-indented to match the original line's indentation so that
/// authored plaintext layout (indented commands, aligned blocks) survives.
pub(super) fn render_plaintext_lines(content: &str, wrap_width: usize) -> Vec<Line<'static>> {
    let wrap_width = wrap_width.max(1);
    let mut lines: Vec<Line<'static>> = Vec::new();

    for raw_line in content.split('\n') {
        let raw_line = raw_line.trim_end_matches('\r');
        if raw_line.trim().is_empty() {
            lines.push(Line::from(String::new()));
            continue;
        }

        // Preserve the line's leading indentation (tabs normalized to spaces).
        // Wrapped continuation lines reuse this indent so authored plaintext
        // layout (indented commands, aligned blocks) survives. If the indent
        // leaves no room for content, fall back to no continuation indent.
        let indent: String = raw_line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { ' ' } else { c })
            .collect();
        let indent_width = indent.width();
        let cont_indent = if indent_width < wrap_width {
            indent.as_str()
        } else {
            ""
        };
        let body = raw_line.trim_start_matches([' ', '\t']);

        // Width available to content on each wrapped line.
        let avail = wrap_width.saturating_sub(cont_indent.width()).max(1);

        // `current` always begins with the active indent; `content_width`
        // tracks how much real content sits after that indent on this visual
        // line (so we know whether to insert a separating space and when to
        // wrap).
        let mut current = indent.clone();
        let mut content_width = 0usize;

        for word in body.split_whitespace() {
            let word_width = word.width();

            // Hard-split a token wider than the available content width.
            if word_width > avail {
                if content_width > 0 {
                    lines.push(Line::from(std::mem::take(&mut current)));
                }
                for chunk in split_by_display_width(word, avail) {
                    lines.push(Line::from(format!("{}{}", cont_indent, chunk)));
                }
                current = cont_indent.to_string();
                content_width = 0;
                continue;
            }

            let sep = if content_width > 0 { 1 } else { 0 };
            if content_width > 0 && content_width + sep + word_width > avail {
                lines.push(Line::from(std::mem::take(&mut current)));
                current = cont_indent.to_string();
                content_width = 0;
            }
            if content_width > 0 {
                current.push(' ');
                content_width += 1;
            }
            current.push_str(word);
            content_width += word_width;
        }

        lines.push(Line::from(current));
    }

    if lines.is_empty() {
        lines.push(Line::from(String::new()));
    }
    lines
}

/// Render the full agentgrep tool output inline beneath the tool summary line.
/// Each output line is prefixed with a dim left border and indented so it reads
/// as a nested block. Long lines are hard-split to the available width and the
/// block is capped so a giant search result cannot flood the transcript.
pub(super) fn render_agentgrep_output_body(content: &str, row_width: usize) -> Vec<Line<'static>> {
    const MAX_BODY_LINES: usize = 400;
    let border = "    │ ";
    let border_width = UnicodeWidthStr::width(border);
    let avail = row_width.saturating_sub(border_width).max(1);

    let mut out: Vec<Line<'static>> = Vec::new();
    let source_lines: Vec<&str> = content.split('\n').collect();
    let total = source_lines.len();
    let mut truncated_extra = 0usize;

    'source: for (index, raw_line) in source_lines.into_iter().enumerate() {
        if out.len() >= MAX_BODY_LINES {
            truncated_extra = total - index;
            break;
        }
        let raw_line = raw_line.trim_end_matches('\r');
        if raw_line.is_empty() {
            out.push(Line::from(Span::styled(
                border.to_string(),
                Style::default().fg(dim_color()),
            )));
            continue;
        }
        if UnicodeWidthStr::width(raw_line) <= avail {
            out.push(Line::from(vec![
                Span::styled(border.to_string(), Style::default().fg(dim_color())),
                Span::styled(raw_line.to_string(), Style::default().fg(dim_color())),
            ]));
        } else {
            for chunk in split_by_display_width(raw_line, avail) {
                if out.len() >= MAX_BODY_LINES {
                    // A partly shown line still counts as hidden.
                    truncated_extra = total - index;
                    break 'source;
                }
                out.push(Line::from(vec![
                    Span::styled(border.to_string(), Style::default().fg(dim_color())),
                    Span::styled(chunk, Style::default().fg(dim_color())),
                ]));
            }
        }
    }

    if truncated_extra > 0 {
        out.push(Line::from(Span::styled(
            format!("    │ … {} more lines …", truncated_extra),
            Style::default().fg(dim_color()),
        )));
    }

    out
}
