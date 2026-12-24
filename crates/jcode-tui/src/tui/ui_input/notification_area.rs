// Purpose: Measure and draw the notification row, voice caption and usage reset hint.
// Invariants: The caption is cut by terminal cells and never wraps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/notification_area.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-base/src/usage/model/openai.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui/src/tui/ui_input/voice_preview.rs
// └── external: ratatui [runtime]
use super::super::TuiState;
use super::notification_spans::build_notification_spans;
use super::voice_preview::truncate_cells;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

pub(crate) fn openai_reset_status_hint(
    auth_method: super::super::info_widget::AuthMethod,
    usage: &crate::usage::OpenAIUsageData,
    account_label: Option<&str>,
) -> Option<String> {
    if auth_method != super::super::info_widget::AuthMethod::OpenAIOAuth
        || !usage.banked_reset_available_for_account(account_label)
    {
        return None;
    }
    let credits = usage.openai_reset_credits.as_ref()?;
    let count = credits.available_count;
    let noun = if count == 1 { "reset" } else { "resets" };
    let mut expiries = Vec::new();
    for expiry in credits
        .available_expirations
        .iter()
        .take(count.try_into().unwrap_or(usize::MAX))
    {
        if let Some(expiry) = expiry
            .as_deref()
            .and_then(|expiry| chrono::DateTime::parse_from_rfc3339(expiry).ok())
        {
            expiries.push(expiry);
        }
    }
    let detail = expiries.into_iter().min().map_or_else(
        || "expiry unknown".to_string(),
        |expiry| {
            format!(
                "expires in {}",
                crate::usage::format_reset_time(&expiry.to_rfc3339())
            )
        },
    );
    Some(format!("{count} {noun} available · {detail} · /reset"))
}

pub(super) fn caption_line(row: &crate::tui::JarvisCaption, width: u16) -> Line<'static> {
    let (prefix, color) = match row.score {
        None => ("Heard: ".to_owned(), Color::DarkGray),
        Some((p, accepted)) => {
            let label = if accepted { "Trigger" } else { "Heard" };
            let color = if accepted {
                Color::Green
            } else if p >= 0.5 {
                Color::Yellow
            } else {
                Color::DarkGray
            };
            (format!("{:.0}% {label}: ", p * 100.0), color)
        }
    };
    Line::styled(
        truncate_cells(&format!("{prefix}{}", row.text), width as usize),
        Style::default().fg(color),
    )
}

fn notification_lines(app: &dyn TuiState, width: u16) -> Vec<Line<'static>> {
    let spans = build_notification_spans(app);
    if width == 0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for row in app.jarvis_transcript().into_iter().flatten() {
        lines.push(caption_line(row, width));
    }
    if !spans.is_empty() {
        lines.push(jcode_tui_render::truncate_line_with_ellipsis_to_width(
            &Line::from(spans),
            usize::from(width),
        ));
    }
    lines
        .into_iter()
        .map(|line| {
            if app.centered_mode() {
                line.alignment(Alignment::Center)
            } else {
                line
            }
        })
        .collect()
}

pub(in super::super) fn notification_height(app: &dyn TuiState, width: u16) -> u16 {
    if app.openai_reset_hint().is_some() {
        notification_lines(app, width)
            .len()
            .try_into()
            .unwrap_or(u16::MAX)
    } else {
        u16::from(app.has_notification())
            + app.jarvis_transcript().map_or(0, |rows| rows.len() as u16)
    }
}

pub(in super::super) fn draw_notification(frame: &mut Frame, app: &dyn TuiState, area: Rect) {
    frame.render_widget(Paragraph::new(notification_lines(app, area.width)), area);
}
