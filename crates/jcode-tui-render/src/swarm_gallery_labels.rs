// Purpose: Measure, shorten and clamp styled worker labels and align the status badge and age in panel rows.
// Invariants: Budget glyphs by terminal columns and stop a partially fitting span before a wide character crosses the boundary.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// └── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
//! Cell-width-safe gallery labels.

pub(crate) fn truncate_label(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    if disp_w(s) <= max {
        return s.to_string();
    }
    if max <= 1 {
        return "…".to_string();
    }
    let target = max - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > target {
            break;
        }
        used += cw;
        out.push(ch);
    }
    out.push('…');
    out
}

/// Terminal display width of a string (wide glyphs like 🐝 count as 2).
pub(crate) fn disp_w(s: &str) -> usize {
    use unicode_width::UnicodeWidthStr;
    s.width()
}

/// Number of decimal digits in `n` (for budgeting "+N" markers).
pub(crate) fn count_digits(n: usize) -> usize {
    let mut n = n.max(1);
    let mut d = 0;
    while n > 0 {
        d += 1;
        n /= 10;
    }
    d
}

use super::member::{GalleryMember, role_glyph, status_accent};
use jcode_tui_style::color::rgb;
use ratatui::prelude::{Line, Span, Style};

/// One bounded row with the agent identity, status, and age.
pub(super) fn list_row(
    member: &GalleryMember,
    selected: bool,
    focused: bool,
    width: usize,
) -> Line<'static> {
    let accent = status_accent(&member.status);
    let marker = if selected { "▸ " } else { "  " };
    let glyph = match role_glyph(member.role.as_deref()) {
        Some(glyph) => format!("{glyph} "),
        None => String::new(),
    };

    // Badge + age live on the right; build them first to know how much room the
    // label gets.
    let badge = format!("[{}]", member.status);
    let age = member
        .body
        .iter()
        .rev()
        .find_map(|l| l.strip_prefix("· ").map(|s| s.trim_end_matches(" ago")))
        .map(|a| a.to_string());

    let marker_w = 2;
    let glyph_w = disp_w(&glyph);
    let badge_w = disp_w(&badge);
    let age_w = age.as_ref().map(|a| disp_w(a) + 1).unwrap_or(0);
    // Reserve: marker + glyph + label + space + badge + space + age.
    let reserved = marker_w + glyph_w + 1 + badge_w + age_w + 1;
    let label_budget = width.saturating_sub(reserved).max(4);
    let label = truncate_label(&member.label, label_budget);
    let label_w = disp_w(&label);

    let label_style = if selected {
        Style::default().fg(rgb(235, 235, 245))
    } else {
        Style::default().fg(rgb(170, 170, 180))
    };
    let marker_style = if selected && focused {
        Style::default().fg(accent)
    } else if selected {
        Style::default().fg(rgb(150, 150, 160))
    } else {
        Style::default().fg(rgb(90, 90, 100))
    };

    // Compute filler so the badge/age right-align.
    let used = marker_w + glyph_w + label_w;
    let right_w = badge_w + age_w;
    let filler = width.saturating_sub(used + right_w).max(1);

    let mut spans = vec![Span::styled(marker.to_string(), marker_style)];
    if !glyph.is_empty() {
        spans.push(Span::styled(glyph, Style::default().fg(accent)));
    }
    spans.push(Span::styled(label, label_style));
    spans.push(Span::raw(" ".repeat(filler)));
    spans.push(Span::styled(badge, Style::default().fg(accent)));
    if let Some(age) = age {
        spans.push(Span::styled(
            format!(" {age}"),
            Style::default().fg(rgb(110, 110, 120)),
        ));
    }
    Line::from(spans)
}

/// Truncate a styled line so its display width never exceeds `max_width`.
/// Splits mid-span if needed, dropping a trailing wide glyph that would
/// straddle the boundary.
pub(super) fn clamp_line_to_width(line: &mut Line<'static>, max_width: usize) {
    use unicode_width::UnicodeWidthChar;
    let mut used = 0usize;
    let mut clamped: Vec<Span<'static>> = Vec::new();
    for span in line.spans.drain(..) {
        let w = disp_w(&span.content);
        if used + w <= max_width {
            used += w;
            clamped.push(span);
            continue;
        }
        // Partial span: take chars while they fit.
        let mut taken = String::new();
        for ch in span.content.chars() {
            let cw = ch.width().unwrap_or(0);
            if used + cw > max_width {
                break;
            }
            used += cw;
            taken.push(ch);
        }
        if !taken.is_empty() {
            clamped.push(Span::styled(taken, span.style));
        }
        break;
    }
    line.spans = clamped;
}
