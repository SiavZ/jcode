// Purpose: Render the usage report as provider cards or as a plain box.
// Invariants: Never draw a row wider than the terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_activity.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_activity_pair_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_card_layout.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_provider_card.rs
// └── crates/jcode-tui/src/tui/ui_messages/usage_report.rs
//! Usage report formatting and width-bounded rendering.
use super::*;

#[path = "usage_activity.rs"]
mod usage_activity;
#[path = "usage_card_layout.rs"]
mod usage_card_layout;
#[path = "usage_provider_card.rs"]
mod usage_provider_card;
#[path = "usage_report.rs"]
mod usage_report;
use usage_activity::activity_summary_lines;
use usage_card_layout::{card_title_spans, card_top_border, clip_to_width, note_spans, wrap_words};
use usage_provider_card::ProviderCard;
#[cfg(test)]
use usage_provider_card::{CardRow, CardStatus};
use usage_report::{
    usage_report_lines, usage_styled_line, usage_utilization_style, usage_wrap_lines,
};

pub(crate) fn render_usage_message(
    msg: &DisplayMessage,
    width: u16,
    _diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    let width = usize::from(width);
    if width == 0 {
        return Vec::new();
    }
    if let Some(card) = ProviderCard::parse(&msg.content) {
        return card.render(msg.title.as_deref().unwrap_or("Usage"), width);
    }
    let border_style = Style::default().fg(rgb(120, 140, 190));
    let title = msg.title.as_deref().unwrap_or("Usage");
    // Keep the usual right margin when there is room. The shared box helper
    // needs at least six content cells, so tiny terminals use unboxed rows.
    let box_width = if width >= 14 { width - 4 } else { width }.min(100);
    let boxed = box_width >= 10;
    let content_width = if boxed { box_width - 4 } else { width };
    let raw_lines: Vec<_> = msg.content.lines().collect();
    let mut content: Vec<_> = raw_lines
        .iter()
        .enumerate()
        .flat_map(|(index, raw)| {
            if raw.is_empty()
                && index > 0
                && raw_lines[index - 1].starts_with("  ")
                && raw_lines.get(index + 1).is_some_and(|next| {
                    next.starts_with("+ ") || next.starts_with("~ ") || next.starts_with("! ")
                })
            {
                vec![Line::from(Span::styled(
                    "  ──────",
                    Style::default().fg(dim_color()),
                ))]
            } else {
                usage_report_lines(raw, content_width)
            }
        })
        .collect();
    if content.is_empty() {
        content.push(usage_styled_line("No usage data available."));
    }
    let mut content = usage_wrap_lines(content, content_width);
    if !boxed {
        return content;
    }
    // render_rounded_box already fits its contents, but returns nothing when
    // both the title and every content row are shorter than six cells.
    if content.iter().all(|line| line.width() < 6) {
        let padding = 6 - content[0].width();
        content[0].spans.push(Span::raw(" ".repeat(padding)));
    }
    render_rounded_box(title, content, box_width, border_style)
}

/// Widest a provider card grows. Cards share one width so a stack of them
/// lines up instead of ending in a ragged right edge.
const CARD_MAX_WIDTH: usize = 64;
const LABEL_STYLE: (u8, u8, u8) = (140, 140, 150);
const VALUE_STYLE: (u8, u8, u8) = (215, 215, 225);
const ACCENT_STYLE: (u8, u8, u8) = (140, 180, 255);

#[cfg(test)]
#[path = "usage_activity_pair_tests.rs"]
mod activity_pair_tests;

#[cfg(test)]
mod card_parse_error_tests {
    use super::*;

    #[test]
    fn activity_table_aligns_metrics_and_preserves_caveats() {
        let lifetime = "10.923 Bil in · 30.130 Mil out · 10.562 Bil cached · $5296.96 est. + unknown cost (3,817 unpriced) · partial tokens · since 2026-09-06";
        let lines = activity_summary_lines("No recorded usage", lifetime, 58);
        let text = lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Jcode usage"));
        assert!(text.contains("Today"));
        assert!(text.contains("Lifetime"));
        for expected in [
            "10.92B",
            "10.56B",
            "30.13M",
            "$5,296.96*",
            "3,817 unpriced",
            "partial tokens",
            "since 2026-09-06",
        ] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        assert_eq!(lines[2].spans[1].style.fg, usage_utilization_style(0.0).fg);
        for width in 1..65 {
            let card = ProviderCard::parse(&format!("*ok\tready\n: Today\tNo recorded usage\n: Lifetime\t{lifetime}\n: Tracking\told caveat")).unwrap().render("OpenAI", width);
            assert!(
                card.iter().all(|line| line.width() <= width),
                "width {width}"
            );
        }
    }

    #[test]
    fn narrow_activity_stacks_periods_and_keeps_cache_creation() {
        let lines = activity_summary_lines(
            "No recorded usage",
            "100 in · 20 out · 40 cache creation · cost unknown",
            24,
        );
        let text = lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("No recorded usage"));
        assert!(text.contains("Cache creation"));
        assert!(text.contains("Unknown*"));
        assert!(lines.iter().all(|line| line.width() <= 24));
    }

    #[test]
    fn invalid_header_falls_back_and_invalid_gauge_remains_visible() {
        assert!(ProviderCard::parse("*%\tnot-a-number").is_none());
        let card = ProviderCard::parse("*ok\tReady\n= Window\tbad\tsoon").unwrap();
        assert!(matches!(card.rows[0], CardRow::Note("Window\tbad\tsoon")));
        let card = ProviderCard::parse("*%\t42.4\n= Window\t101%\tsoon").unwrap();
        assert!(matches!(card.status, CardStatus::Peak(42)));
        assert!(matches!(card.rows[0], CardRow::Gauge { used: 100, .. }));
    }
}
