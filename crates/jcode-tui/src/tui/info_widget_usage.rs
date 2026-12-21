// Purpose: Render quota, startup, stale and exhausted states for standalone and compact usage displays.
// Invariants: Keep a limit rejection visible without a snapshot. Render only reported windows and fit masked hints to available cells.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_tests.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// └── crates/jcode-tui/src/tui/info_widget_usage_tests.rs
use super::frame::{self, Framed};
use super::text::clip;

#[cfg(test)]
use super::usage_bars::render_inline_limit_bar;
use super::usage_bars::render_labeled_bar;
use super::{InfoWidgetData, UsageInfo, UsageProvider};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

pub(in crate::tui) fn startup_usage_lines(width: u16) -> Vec<Line<'static>> {
    ["OpenAI limits", "Loading…"]
        .into_iter()
        .map(|text| {
            Line::from(Span::styled(
                clip(text, width as usize),
                Style::default().fg(rgb(140, 140, 150)),
            ))
        })
        .collect()
}

/// Border layout: `Claude limits` top-left with one bar per window in the
/// body. Cost-based providers show token counts instead.
pub(super) fn render_usage_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.usage_info else {
        return Framed::default();
    };
    if info.limit_reached {
        let label = info.provider.label();
        let title = if label.is_empty() {
            frame::label("Limits")
        } else {
            frame::label(format!("{} limits", label))
        };
        return with_account_hint(
            Framed::body(vec![usage_limit_reached_line()])
                .title(title)
                .footer(frame::dim(
                    info.five_hour_resets_at
                        .as_deref()
                        .or(info.seven_day_resets_at.as_deref())
                        .map(|reset| format!("Reset {}", crate::usage::format_reset_time(reset)))
                        .unwrap_or_else(|| "reset unknown".into()),
                )),
            info,
        );
    }
    if !info.should_render() && !info.stale {
        return if matches!(info.provider, UsageProvider::Anthropic) {
            with_account_hint(
                Framed::body(vec![Line::from("Usage unavailable")])
                    .title(frame::label("Anthropic limits"))
                    .footer(frame::dim("refresh pending/failed")),
                info,
            )
        } else {
            Framed::default()
        };
    }

    match info.provider {
        UsageProvider::Copilot | UsageProvider::CostBased => {
            let title = if info.provider == UsageProvider::Copilot {
                "Copilot tokens"
            } else {
                "API tokens"
            };
            let footer = info
                .token_caveat()
                .map(str::to_owned)
                .unwrap_or_else(|| token_output_share(info));
            Framed::body(vec![token_line(info, inner.width, None)])
                .title(frame::label(title))
                .footer(frame::dim(footer))
        }
        _ => {
            let five_hr_used = (info.five_hour * 100.0).round().clamp(0.0, 100.0) as u8;
            let seven_day_used = (info.seven_day * 100.0).round().clamp(0.0, 100.0) as u8;
            let five_hr_left = 100u8.saturating_sub(five_hr_used);
            let seven_day_left = 100u8.saturating_sub(seven_day_used);

            let five_hr_reset = info
                .five_hour_resets_at
                .as_deref()
                .map(crate::usage::format_reset_time);
            let seven_day_reset = info
                .seven_day_resets_at
                .as_deref()
                .map(crate::usage::format_reset_time);

            let mut lines = Vec::new();
            let label = info.provider.label();
            let title = if label.is_empty() {
                frame::label("Limits")
            } else {
                frame::label(usage_title(info))
            };
            if let Some(primary_label) = info.primary_limit_label.as_deref() {
                lines.push(render_labeled_bar(
                    primary_label,
                    five_hr_used,
                    five_hr_left,
                    five_hr_reset.as_deref(),
                    inner.width,
                    data.usage_display_used,
                ));
            }
            if let Some(secondary_label) = info.secondary_limit_label.as_deref() {
                lines.push(render_labeled_bar(
                    secondary_label,
                    seven_day_used,
                    seven_day_left,
                    seven_day_reset.as_deref(),
                    inner.width,
                    data.usage_display_used,
                ));
            }
            if let Some(spark_usage) = info.spark {
                let spark_used = (spark_usage * 100.0).round().clamp(0.0, 100.0) as u8;
                let spark_left = 100u8.saturating_sub(spark_used);
                let spark_reset = info
                    .spark_resets_at
                    .as_deref()
                    .map(crate::usage::format_reset_time);
                lines.push(render_labeled_bar(
                    "Spark",
                    spark_used,
                    spark_left,
                    spark_reset.as_deref(),
                    inner.width,
                    data.usage_display_used,
                ));
            }
            with_account_hint(
                Framed::body(lines)
                    .title(title)
                    .footer(frame::dim("▰ used")),
                info,
            )
        }
    }
}

/// Masked account email on the bottom-right border. The top border already
/// holds the provider title, and the usual ~29-column widget cannot fit both;
/// the lone footer slot truncates with an ellipsis instead of wrapping.
fn with_account_hint(mut framed: Framed, info: &UsageInfo) -> Framed {
    match info.account_hint.as_deref().filter(|hint| !hint.is_empty()) {
        Some(hint) => {
            framed.footer = None;
            framed.footer_right(frame::dim(hint.to_string()))
        }
        None => framed,
    }
}

/// The standalone widget has a footer for the caveat. In a narrow overview put
/// it first so truncation never makes a partial report look complete.
fn token_line(info: &UsageInfo, width: u16, caveat: Option<&str>) -> Line<'static> {
    let width = usize::from(width);
    let count = |tokens| {
        if info.tokens_partial && tokens == 0 {
            "?".to_owned()
        } else {
            format_tokens(tokens)
        }
    };
    let input = count(info.input_tokens);
    let output = count(info.output_tokens);
    let counts = format!("{input} in + {output} out");
    let text = match caveat {
        Some(note) if note.width() + 3 + counts.width() <= width => format!("{counts} · {note}"),
        Some(note) => {
            let pair = format!("↑{input} ↓{output}");
            let label = if note.width() + 1 + pair.width() <= width {
                note
            } else if info.tokens_partial {
                "partial"
            } else {
                "price?"
            };
            format!("{label} {pair}")
        }
        None if counts.width() > width => format!("↑{input} ↓{output}"),
        None => counts,
    };
    let line = Line::from(Span::styled(text, Style::default().fg(rgb(140, 140, 150))));
    jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, width)
}

fn token_output_share(info: &UsageInfo) -> String {
    let total = info.input_tokens as f64 + info.output_tokens as f64;
    if total == 0.0 {
        "no tokens yet".into()
    } else {
        format!("{:.0}% output", info.output_tokens as f64 / total * 100.0)
    }
}

fn usage_limit_reached_line() -> Line<'static> {
    Line::from(Span::styled(
        "Usage limit reached",
        Style::default().fg(rgb(255, 190, 80)).bold(),
    ))
}

fn usage_unavailable_line() -> Line<'static> {
    Line::from(Span::styled(
        "Usage unavailable (refresh pending or failed)",
        Style::default().fg(rgb(255, 190, 80)),
    ))
}

fn usage_title(info: &UsageInfo) -> String {
    let stale = if info.stale { " (stale)" } else { "" };
    format!("{} limits{stale}", info.provider.label())
}

pub(crate) fn compact_usage_rows(
    info: &UsageInfo,
    width: u16,
    display_used: bool,
) -> Vec<Line<'static>> {
    render_usage_compact(info, width, display_used)
        .iter()
        .map(|line| jcode_tui_render::truncate_line_with_ellipsis_to_width(line, width as usize))
        .collect()
}

pub(super) fn render_usage_compact(
    info: &UsageInfo,
    width: u16,
    usage_display_used: bool,
) -> Vec<Line<'static>> {
    if info.limit_reached {
        return vec![usage_limit_reached_line()];
    }
    if !info.should_render() && !info.stale {
        return if matches!(info.provider, UsageProvider::Anthropic) {
            vec![usage_unavailable_line()]
        } else {
            Vec::new()
        };
    }

    if matches!(
        info.provider,
        UsageProvider::CostBased | UsageProvider::Copilot
    ) {
        return vec![token_line(info, width, info.token_caveat())];
    }

    let five_hr_used = (info.five_hour * 100.0).round().clamp(0.0, 100.0) as u8;
    let seven_day_used = (info.seven_day * 100.0).round().clamp(0.0, 100.0) as u8;
    let five_hr_left = 100u8.saturating_sub(five_hr_used);
    let seven_day_left = 100u8.saturating_sub(seven_day_used);
    let five_hr_reset = info
        .five_hour_resets_at
        .as_deref()
        .map(crate::usage::format_reset_time);
    let seven_day_reset = info
        .seven_day_resets_at
        .as_deref()
        .map(crate::usage::format_reset_time);

    let mut lines = Vec::new();
    let label = info.provider.label();
    if !label.is_empty() {
        let mut header = usage_title(info);
        if let Some(hint) = info.account_hint.as_deref().filter(|hint| !hint.is_empty()) {
            let with_hint = format!("{header} · {hint}");
            // Chrome must not wrap: keep the hint only when the row fits.
            if UnicodeWidthStr::width(with_hint.as_str()) <= usize::from(width) {
                header = with_hint;
            }
        }
        lines.push(Line::from(vec![Span::styled(
            header,
            Style::default()
                .fg(rgb(140, 140, 150))
                .add_modifier(ratatui::style::Modifier::DIM),
        )]));
    }
    if let Some(primary_label) = info.primary_limit_label.as_deref() {
        lines.push(render_labeled_bar(
            primary_label,
            five_hr_used,
            five_hr_left,
            five_hr_reset.as_deref(),
            width,
            usage_display_used,
        ));
    }
    if let Some(secondary_label) = info.secondary_limit_label.as_deref() {
        lines.push(render_labeled_bar(
            secondary_label,
            seven_day_used,
            seven_day_left,
            seven_day_reset.as_deref(),
            width,
            usage_display_used,
        ));
    }
    if let Some(spark_usage) = info.spark {
        let spark_used = (spark_usage * 100.0).round().clamp(0.0, 100.0) as u8;
        let spark_left = 100u8.saturating_sub(spark_used);
        let spark_reset = info
            .spark_resets_at
            .as_deref()
            .map(crate::usage::format_reset_time);
        lines.push(render_labeled_bar(
            "Spark",
            spark_used,
            spark_left,
            spark_reset.as_deref(),
            width,
            usage_display_used,
        ));
    }
    lines
}

fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        format!("{}", tokens)
    }
}

#[cfg(test)]
#[path = "info_widget_usage_tests.rs"]
mod tests;
