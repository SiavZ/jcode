// Purpose: Build card titles, borders and notes, and clip or wrap their text.
// Invariants: Measure text in terminal cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/usage_card_layout.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// └── crates/jcode-tui/src/tui/ui_messages/usage.rs
use super::*;

/// Provider name in bold, with a qualifier such as "(ChatGPT)" or "- work"
/// dimmed so the brand reads first.
pub(super) fn card_title_spans(title: &str) -> Vec<Span<'static>> {
    let strong = Style::default().fg(Color::White).bold();
    let split = title
        .find(" (")
        .or_else(|| title.find(" - "))
        .or_else(|| title.find(" · "));
    match split {
        Some(index) if index > 0 => vec![
            Span::styled(title[..index].to_owned(), strong),
            Span::styled(title[index..].to_owned(), Style::default().fg(dim_color())),
        ],
        _ => vec![Span::styled(title.to_owned(), strong)],
    }
}

/// `╭─ Title ───────── ● status ─╮`. The title is already wrapped to fit.
/// Move the status into the body when there is no room alongside it.
pub(super) fn card_top_border(
    title: &str,
    status: Vec<Span<'static>>,
    box_width: usize,
    border: Style,
) -> (Line<'static>, bool) {
    let status_width: usize = status.iter().map(|span| span.width()).sum();
    let title_line = Line::from(card_title_spans(title));
    // Spend decorative cells before moving status or losing a login name.
    let space = box_width.saturating_sub(title_line.width() + status_width);
    let mut spans = vec![Span::styled("╭─ ", border)];
    spans.extend(title_line.spans.iter().cloned());
    if space >= 9 {
        spans.push(Span::styled(format!(" {} ", "─".repeat(space - 8)), border));
        spans.extend(status);
        spans.push(Span::styled(" ─╮", border));
    } else if space >= 6 {
        spans.push(Span::raw(" ".repeat(space - 5)));
        spans.extend(status);
        spans.push(Span::styled(" ╮", border));
    } else {
        let fill = box_width.saturating_sub(5 + title_line.width()).max(1);
        spans.push(Span::styled(format!(" {}╮", "─".repeat(fill)), border));
    }
    (Line::from(spans), space >= 6)
}

/// Dim note text with `code` spans picked out in the accent color, so slash
/// commands in hints stand out.
pub(super) fn note_spans(text: &str) -> Vec<Span<'static>> {
    text.split('`')
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(index, part)| {
            let color = if index % 2 == 1 {
                rgb(ACCENT_STYLE.0, ACCENT_STYLE.1, ACCENT_STYLE.2)
            } else {
                dim_color()
            };
            Span::styled(part.to_owned(), Style::default().fg(color))
        })
        .collect()
}

pub(super) fn clip_to_width(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cells = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cells + 1 > width {
            break;
        }
        out.push(ch);
        used += cells;
    }
    if width > 0 {
        out.push('…');
    }
    out
}

/// Greedy word wrap by display cells. Words wider than the line are split.
pub(super) fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let gap = usize::from(!current.is_empty());
        if current.width() + gap + word.width() <= width {
            if gap == 1 {
                current.push(' ');
            }
            current.push_str(word);
            continue;
        }
        if !current.is_empty() {
            lines.push(std::mem::take(&mut current));
        }
        for ch in word.chars() {
            let cells = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if current.width() + cells > width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current.push(ch);
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}
