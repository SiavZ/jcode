// Purpose: Wrap prose, indent lines, fit selections and format parameter and skill token labels.
// Invariants: Measure terminal cells for wrapping and keep the end of clipped editable text visible.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_mcp.rs
// ├── crates/jcode-tui/src/tui/dialog_rendering.rs
// └── crates/jcode-tui/src/tui/dialog_tests.rs
use super::*;

/// Prefix a line with `n` spaces.
pub(super) fn indent(mut line: Line<'static>, n: usize) -> Line<'static> {
    line.spans.insert(0, Span::raw(" ".repeat(n)));
    line
}

/// `room` rows of `rows` around `selected`, with `↑ N more` / `↓ N more`
/// markers counting hidden rows, like Claude Code's scrolling lists.
pub(super) fn window(
    rows: Vec<Line<'static>>,
    selected: usize,
    room: usize,
    dim: Style,
) -> Vec<Line<'static>> {
    let total = rows.len();
    if total <= room || room < 3 {
        return rows.into_iter().take(room.max(total.min(room))).collect();
    }
    // Two marker rows may be needed; keep the selection inside the window.
    let inner = room.saturating_sub(2).max(1);
    let start = selected.saturating_sub(inner / 2).min(total - inner);
    let mut start = start;
    let mut end = (start + inner).min(total);
    // Without a top marker the window can use that row, same at the bottom.
    if start == 0 {
        end = (room - 1).min(total);
    } else if end == total {
        start = total.saturating_sub(room - 1);
    }
    let mut out = Vec::with_capacity(room);
    if start > 0 {
        out.push(Line::from(Span::styled(format!("  ↑ {start} more"), dim)));
    }
    out.extend(rows.into_iter().skip(start).take(end - start));
    if end < total {
        out.push(Line::from(Span::styled(
            format!("  ↓ {} more", total - end),
            dim,
        )));
    }
    out
}

/// One parameter of the tool page: `● name (required): type - description`,
/// with the name plain and the rest dim, wrapped under the bullet.
pub(super) fn param_lines(param: &str, width: usize) -> Vec<Line<'static>> {
    let dim = Style::default().fg(dim_color());
    let (name, rest) = param.split_once('\u{1f}').unwrap_or((param, ""));
    let (required, rest) = match rest.strip_prefix("required\u{1f}") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let lead = format!("  ● {name}");
    let req = if required { " (required)" } else { "" };
    let first_width = width.saturating_sub(lead.width() + req.width() + 2).max(10);
    let wrapped = wrap(rest, first_width);
    let mut lines = Vec::new();
    for (index, chunk) in wrapped.into_iter().enumerate() {
        if index == 0 {
            lines.push(Line::from(vec![
                Span::raw(lead.clone()),
                Span::styled(req.to_string(), dim),
                Span::raw(": "),
                Span::styled(chunk, dim),
            ]));
        } else {
            lines.push(Line::from(Span::styled(format!("    {chunk}"), dim)));
        }
    }
    lines
}

pub(super) fn skill_tokens(row: &SkillRow) -> usize {
    crate::util::estimate_tokens(&format!("{} {}", row.name, row.description))
}

/// Claude Code's listing-cost label: `< 20 tok` or `~N tok` to the nearest 10.
pub(super) fn format_tokens(tokens: usize) -> String {
    if tokens < 20 {
        "< 20 tok".to_string()
    } else {
        format!("~{} tok", (tokens + 5) / 10 * 10)
    }
}

/// `…` plus the end of `text` when it is wider than `max` cells.
pub(super) fn keep_tail(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let mut tail = Vec::new();
    let mut used = 1;
    for ch in text.chars().rev() {
        used += ch.width().unwrap_or(0);
        if used > max {
            break;
        }
        tail.push(ch);
    }
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

pub(super) fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Greedy word wrap by display width; overlong words are split.
pub(super) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let indent: String = raw.chars().take_while(|c| *c == ' ').collect();
        let mut line = String::new();
        for word in raw.split_whitespace() {
            let needed = if line.is_empty() {
                indent.width()
            } else {
                line.width() + 1
            };
            if !line.is_empty() && needed + word.width() > width {
                out.push(std::mem::take(&mut line));
            }
            if line.is_empty() {
                line.push_str(&indent);
            } else {
                line.push(' ');
            }
            for ch in word.chars() {
                if line.width() + ch.width().unwrap_or(0) > width && !line.trim().is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                line.push(ch);
            }
        }
        out.push(line);
    }
    out
}
