// Purpose: Parse one provider section of the usage report and render it as a card.
// Invariants: Reuse the info widget limit bar and never overflow the given width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/usage_provider_card.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_activity.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage_card_layout.rs
// └── crates/jcode-tui/src/tui/ui_messages/usage_report.rs
use super::*;

/// A per-provider `/usage` card. `App::format_usage_provider_card` writes the
/// row protocol: a `*level\tstatus` header, then `= label\tpct\treset` gauges,
/// `: key\tvalue` details (`+` for a highlighted value), `! alert`, `- note`,
/// and blank spacer rows.
pub(super) struct ProviderCard<'a> {
    pub(super) status: CardStatus<'a>,
    pub(super) rows: Vec<CardRow<'a>>,
}

pub(super) enum CardStatus<'a> {
    /// Peak utilization across the provider's windows, in percent used.
    Peak(u8),
    Level(&'a str, &'a str),
}

pub(super) enum CardRow<'a> {
    Gauge {
        label: &'a str,
        used: u8,
        reset: Option<&'a str>,
    },
    Detail {
        key: &'a str,
        value: &'a str,
        positive: bool,
    },
    Alert(&'a str),
    Note(&'a str),
    Spacer,
}

fn parse_card_percent(text: &str) -> Option<f32> {
    match text.parse::<f32>() {
        Ok(value) => Some(value),
        Err(error) => {
            crate::logging::info(&format!(
                "Invalid usage card percentage, rendering as text: {error}"
            ));
            None
        }
    }
}

impl<'a> ProviderCard<'a> {
    pub(super) fn parse(content: &'a str) -> Option<Self> {
        let mut lines = content.lines();
        let (level, text) = lines.next()?.strip_prefix('*')?.split_once('\t')?;
        let status = if level == "%" {
            CardStatus::Peak(parse_card_percent(text)?.round().clamp(0.0, 100.0) as u8)
        } else {
            CardStatus::Level(level, text)
        };
        let rows = lines
            .map(|raw| {
                let detail = |rest: &'a str, positive| match rest.split_once('\t') {
                    Some((key, value)) => CardRow::Detail {
                        key,
                        value,
                        positive,
                    },
                    None => CardRow::Note(rest),
                };
                if raw.trim().is_empty() {
                    CardRow::Spacer
                } else if let Some(rest) = raw.strip_prefix("= ") {
                    let mut parts = rest.splitn(3, '\t');
                    let Some(label) = parts.next() else {
                        return CardRow::Note(rest);
                    };
                    match parts
                        .next()
                        .and_then(|pct| parse_card_percent(pct.trim_end_matches('%')))
                    {
                        Some(pct) => CardRow::Gauge {
                            label,
                            used: pct.round().clamp(0.0, 100.0) as u8,
                            reset: parts.next().filter(|reset| !reset.is_empty()),
                        },
                        None => CardRow::Note(rest),
                    }
                } else if let Some(rest) = raw.strip_prefix(": ") {
                    detail(rest, false)
                } else if let Some(rest) = raw.strip_prefix("+ ") {
                    detail(rest, true)
                } else if let Some(rest) = raw.strip_prefix("! ") {
                    CardRow::Alert(rest)
                } else {
                    CardRow::Note(raw.strip_prefix("- ").unwrap_or(raw))
                }
            })
            .collect();
        Some(Self { status, rows })
    }

    fn status_spans(&self, display_used: bool) -> Vec<Span<'static>> {
        use crate::tui::info_widget::usage_limit_color;
        let (color, text) = match self.status {
            CardStatus::Peak(used) => (
                usage_limit_color(100 - used),
                if display_used {
                    format!("{used}% used")
                } else {
                    format!("{}% left", 100 - used)
                },
            ),
            CardStatus::Level(level, text) => (
                match level {
                    "ok" => usage_limit_color(100),
                    "warn" => usage_limit_color(50),
                    "crit" => usage_limit_color(0),
                    "busy" => rgb(ACCENT_STYLE.0, ACCENT_STYLE.1, ACCENT_STYLE.2),
                    _ => dim_color(),
                },
                text.to_owned(),
            ),
        };
        let dot = if matches!(self.status, CardStatus::Level("busy", _)) {
            "◌ "
        } else {
            "● "
        };
        vec![
            Span::styled(dot, Style::default().fg(color)),
            Span::styled(text, Style::default().fg(color).bold()),
        ]
    }

    pub(super) fn render(&self, title: &str, width: usize) -> Vec<Line<'static>> {
        let display_used = crate::config::config().display.usage_display_used();
        let box_width = if width >= 14 { width - 4 } else { width }.min(CARD_MAX_WIDTH);
        let status = self.status_spans(display_used);
        if box_width < 18 {
            // Too narrow for a frame. Reflow rather than losing a login name,
            // cost qualifier or the end of a percentage to an ellipsis.
            let mut lines = vec![Line::from(card_title_spans(title)), Line::from(status)];
            lines.extend(self.body_lines(width, display_used));
            return usage_wrap_lines(lines, width);
        }
        let border = Style::default().fg(rgb(120, 140, 190));
        let inner = box_width - 6;
        let title_rows = wrap_words(title, inner);
        let (top, status_in_border) =
            card_top_border(&title_rows[0], status.clone(), box_width, border);
        let mut body = Vec::new();
        if !status_in_border {
            // Keep the status in the first row even on multi-row account names.
            body.extend(usage_wrap_lines(vec![Line::from(status)], inner));
        }
        // The qualifier can be the only difference between two logins.
        body.extend(
            title_rows
                .into_iter()
                .skip(1)
                .map(|part| Line::from(Span::styled(part, Style::default().fg(dim_color())))),
        );
        body.extend(self.body_lines(inner, display_used));
        let mut lines = vec![top];
        for line in body {
            let line = super::truncate_line_with_ellipsis_to_width(&line, inner);
            let pad = inner.saturating_sub(line.width());
            let mut spans = vec![Span::styled("│  ", border)];
            spans.extend(line.spans);
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled("  │", border));
            lines.push(Line::from(spans));
        }
        lines.push(Line::from(Span::styled(
            format!("╰{}╯", "─".repeat(box_width - 2)),
            border,
        )));
        lines
    }

    pub(super) fn body_lines(&self, inner: usize, display_used: bool) -> Vec<Line<'static>> {
        use crate::tui::info_widget::LimitBar;
        const MIN_BAR: usize = 6;
        const PERCENT: usize = 10; // " 100% left"
        let label_style = Style::default().fg(rgb(LABEL_STYLE.0, LABEL_STYLE.1, LABEL_STYLE.2));
        let value_style = Style::default().fg(rgb(VALUE_STYLE.0, VALUE_STYLE.1, VALUE_STYLE.2));
        let countdown_style = Style::default().fg(rgb(110, 110, 125));
        let countdown = |reset: &str| format!("↻ {reset}");
        let widest = |f: &dyn Fn(&CardRow<'a>) -> Option<usize>| {
            self.rows.iter().filter_map(f).max().unwrap_or(0)
        };
        let gauge_label = widest(&|row| match row {
            CardRow::Gauge { label, .. } => Some(label.width()),
            _ => None,
        });
        let detail_key = widest(&|row| match row {
            CardRow::Detail { key, .. } => Some(key.width()),
            _ => None,
        });
        let countdown_width = widest(&|row| match row {
            CardRow::Gauge {
                reset: Some(reset), ..
            } => Some(2 + countdown(reset).width()),
            _ => None,
        });
        // Gauges sit on one row (label, bar, percent, countdown) when they all
        // fit. Otherwise each label moves above its bar with the countdown
        // right-aligned beside it, so nothing is truncated or dropped.
        let inline = gauge_label.max(detail_key) + 2 + MIN_BAR + PERCENT + countdown_width <= inner;
        // Details align with the gauge labels when gauges are inline.
        let column = if inline {
            gauge_label.max(detail_key)
        } else {
            detail_key
        };
        // Details stay beside their keys unless any value would have to split
        // a word, then every detail stacks under its key so the card reads
        // consistently.
        let value_width = inner.saturating_sub(column + 2);
        let details_inline = self.rows.iter().all(|row| match row {
            CardRow::Detail { value, .. } => {
                value_width >= 1
                    && value.split_whitespace().map(str::width).max().unwrap_or(0) <= value_width
            }
            _ => true,
        });
        let mut lines: Vec<Line<'static>> = Vec::new();
        let activity = |name: &str| {
            self.rows.iter().find_map(|row| match row {
                CardRow::Detail { key, value, .. } if *key == name => Some(*value),
                _ => None,
            })
        };
        let activity_pair = activity("Today").zip(activity("Lifetime"));
        let mut activity_rendered = false;
        for row in &self.rows {
            if let Some((today, lifetime)) = activity_pair
                && matches!(
                    row,
                    CardRow::Detail {
                        key: "Today" | "Lifetime" | "Tracking",
                        ..
                    }
                )
            {
                if !activity_rendered {
                    lines.extend(activity_summary_lines(today, lifetime, inner));
                    activity_rendered = true;
                }
                continue;
            }
            match *row {
                CardRow::Gauge { label, used, reset } => {
                    let bar = |label: &str, label_column, countdown_column| {
                        LimitBar {
                            label,
                            label_column,
                            used_pct: used,
                            left_pct: 100 - used,
                            reset_time: reset,
                            width: u16::try_from(inner).unwrap_or(u16::MAX),
                            display_used,
                            columns: Some(countdown_column),
                        }
                        .render()
                    };
                    if inline {
                        lines.push(bar(label, column + 2, countdown_width));
                    } else {
                        // Label above the bar, wrapped rather than clipped, with
                        // the countdown right-aligned on the label's last line
                        // (or its own line when the card is very narrow).
                        let tail = match reset {
                            Some(reset) => countdown(reset),
                            None => String::new(),
                        };
                        let room = inner.saturating_sub(tail.width() + 2);
                        let (parts, tail_inline) = if tail.is_empty() {
                            (wrap_words(label, inner), true)
                        } else if room >= 6 {
                            (wrap_words(label, room), true)
                        } else {
                            (wrap_words(label, inner), false)
                        };
                        let last = parts.len().saturating_sub(1);
                        for (index, part) in parts.into_iter().enumerate() {
                            let gap = inner.saturating_sub(part.width() + tail.width());
                            let mut spans = vec![Span::styled(part, label_style)];
                            if index == last && tail_inline && !tail.is_empty() {
                                spans.push(Span::raw(" ".repeat(gap)));
                                spans.push(Span::styled(tail.clone(), countdown_style));
                            }
                            lines.push(Line::from(spans));
                        }
                        if !tail_inline {
                            let pad = inner.saturating_sub(tail.width());
                            lines.push(Line::from(vec![
                                Span::raw(" ".repeat(pad)),
                                Span::styled(tail, countdown_style),
                            ]));
                        }
                        lines.push(bar("", 0, 0));
                    }
                }
                CardRow::Detail {
                    key,
                    value,
                    positive,
                } => {
                    let style = if positive {
                        usage_utilization_style(0.0).bold()
                    } else {
                        value_style
                    };
                    if details_inline {
                        let key = clip_to_width(key, column);
                        let key_cell = format!("{key}{}", " ".repeat(column + 2 - key.width()));
                        for (index, part) in wrap_words(value, value_width).into_iter().enumerate()
                        {
                            let lead = if index == 0 {
                                key_cell.clone()
                            } else {
                                " ".repeat(column + 2)
                            };
                            lines.push(Line::from(vec![
                                Span::styled(lead, label_style),
                                Span::styled(part, style),
                            ]));
                        }
                    } else {
                        for part in wrap_words(key, inner) {
                            lines.push(Line::from(Span::styled(part, label_style)));
                        }
                        for part in wrap_words(value, inner.saturating_sub(2).max(1)) {
                            lines
                                .push(Line::from(vec![Span::raw("  "), Span::styled(part, style)]));
                        }
                    }
                }
                CardRow::Alert(text) => {
                    let style = Style::default().fg(crate::tui::info_widget::usage_limit_color(0));
                    for (index, part) in wrap_words(text, inner.saturating_sub(2).max(1))
                        .into_iter()
                        .enumerate()
                    {
                        let lead = if index == 0 { "▲ " } else { "  " };
                        lines.push(Line::from(vec![
                            Span::styled(lead, style),
                            Span::styled(part, style),
                        ]));
                    }
                }
                CardRow::Note(text) => {
                    for part in wrap_words(text, inner.max(1)) {
                        lines.push(Line::from(note_spans(&part)));
                    }
                }
                CardRow::Spacer => {
                    if lines.last().is_some_and(|line| line.width() > 0) {
                        lines.push(Line::default());
                    }
                }
            }
        }
        while lines.last().is_some_and(|line| line.width() == 0) {
            lines.pop();
        }
        lines
    }
}
