// Purpose: Format cached SSH telemetry, paths, transfer time and resource bars for the overview and VM card.
// Invariants: Honor live connection state over a retained sample. Reject impossible capacity ratios and identify stale resources and probe duration.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// ├── external: chrono [runtime]
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// └── crates/jcode-tui/src/tui/mod.rs
//! Cloud-only details. Probe timing is not network RTT, and retained samples are
//! always marked stale after a failed probe or while reconnecting.
use super::cloud_status::{CloudProbeState, CloudStatusInfo};
use super::info_widget::{
    InfoWidgetData,
    frame::{self, Framed},
    render_usage_limit_bar,
};
use ratatui::prelude::*;
use std::time::SystemTime;
use unicode_width::UnicodeWidthChar;

fn fit(line: Line<'static>, width: u16) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    // Cut at the widget edge with no ellipsis so every cell carries content.
    let mut left = usize::from(width);
    let mut spans = Vec::new();
    for span in line.spans {
        let mut text = String::new();
        for ch in span.content.chars() {
            let cells = ch.width().unwrap_or(0);
            if cells > left {
                break;
            }
            text.push(ch);
            left -= cells;
        }
        // Never let unstyled text fall back to the terminal's pure white.
        let style = if span.style.fg.is_none() {
            span.style.patch(value_style())
        } else {
            span.style
        };
        spans.push(Span::styled(text, style));
        if left == 0 {
            break;
        }
    }
    Line::from(spans)
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

fn row(text: impl Into<String>, width: u16) -> Line<'static> {
    fit(Line::from(clean(&text.into())), width)
}

fn value_style() -> Style {
    Style::default().fg(crate::tui::color_support::rgb(170, 170, 185))
}

/// Dim label, bright value. `label` should include its trailing separator.
fn kv(label: &str, value: impl Into<String>, width: u16) -> Line<'static> {
    fit(
        Line::from(vec![
            frame::dim(clean(label)),
            Span::styled(clean(&value.into()), value_style()),
        ]),
        width,
    )
}

fn state_style(state: &str) -> Style {
    use crate::tui::color_support::rgb;
    match state {
        "Ready" => Style::default().fg(rgb(110, 200, 120)),
        "Loading" | "Reconnecting" => Style::default().fg(rgb(230, 190, 90)),
        _ => Style::default().fg(rgb(230, 100, 100)),
    }
}

/// Show RFC 3339 transfer stamps as local `YYYY-MM-DD HH:MM`.
fn transfer_time(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| raw.to_string())
}

fn path_row(prefix: &str, path: &str, width: u16) -> Line<'static> {
    use unicode_width::UnicodeWidthStr;
    let path = clean(path);
    let full = format!("{prefix}{path}");
    let budget = usize::from(width).saturating_sub(prefix.width() + 1);
    if full.width() <= usize::from(width) || budget == 0 {
        return kv(prefix, path, width);
    }
    let mut suffix = Vec::new();
    let mut cells = 0;
    for ch in path.chars().rev() {
        cells += ch.width().unwrap_or(0);
        if cells > budget {
            break;
        }
        suffix.push(ch);
    }
    kv(
        prefix,
        format!("…{}", suffix.into_iter().rev().collect::<String>()),
        width,
    )
}

fn duration(seconds: u64) -> String {
    if seconds >= 86400 {
        format!("{}d {}h", seconds / 86400, seconds % 86400 / 3600)
    } else if seconds >= 3600 {
        format!("{}h {}m", seconds / 3600, seconds % 3600 / 60)
    } else if seconds >= 60 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

fn elapsed(time: SystemTime) -> String {
    SystemTime::now()
        .duration_since(time)
        .map(|d| duration(d.as_secs()))
        .unwrap_or_else(|_| "unknown".into())
}

fn status<'a>(data: &'a InfoWidgetData, info: &CloudStatusInfo) -> &'a str {
    if let Some(state) = data.cloud_connection.as_deref() {
        return state;
    }
    match info.state {
        CloudProbeState::Loading => "Loading",
        CloudProbeState::Ready => "Ready",
        CloudProbeState::Unavailable => "Unavailable",
    }
}

fn stale(data: &InfoWidgetData, info: &CloudStatusInfo) -> bool {
    info.state != CloudProbeState::Ready || data.cloud_connection.is_some()
}

fn resource(label: &str, used: Option<f64>, width: u16, display_used: bool) -> Line<'static> {
    match used.filter(|v| v.is_finite()) {
        Some(value) => {
            let pct = value.round().clamp(0.0, 100.0) as u8;
            fit(
                render_usage_limit_bar(label, pct, 100 - pct, None, width, display_used),
                width,
            )
        }
        None => kv(&format!("{label}: "), "unavailable", width),
    }
}

fn bytes(value: Option<u64>) -> String {
    value
        .map(|v| format!("{:.0}", v as f64 / 1_073_741_824.0))
        .unwrap_or_else(|| "unknown".into())
}

fn used_ratio(total: Option<u64>, available: Option<u64>) -> Option<f64> {
    let total = total.filter(|v| *v > 0)?;
    let available = available?;
    if available > total {
        return None;
    }
    Some((total - available) as f64 / total as f64 * 100.0)
}

pub(super) fn render_cloud_summary(data: &InfoWidgetData, width: u16) -> Vec<Line<'static>> {
    let Some(info) = &data.cloud_info else {
        return Vec::new();
    };
    vec![row(
        format!(
            "Cloud: {}{}",
            status(data, info),
            if stale(data, info) && info.machine.is_some() {
                " · stale resources"
            } else {
                ""
            }
        ),
        width,
    )]
}

pub(super) fn render_cloud_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.cloud_info else {
        return Framed::default();
    };
    let w = inner.width;
    let machine = info.machine.as_ref();
    let host = machine
        .and_then(|m| m.hostname.as_deref())
        .unwrap_or(&info.host);
    let cores = machine
        .and_then(|m| m.cpu_count)
        .map(|n| format!(" · {n} CPU"))
        .unwrap_or_default();
    let stale_note = if stale(data, info) && machine.is_some() {
        " · stale"
    } else {
        ""
    };
    let mut lines = vec![kv(
        &format!("Machine{stale_note}: "),
        format!("{host}{cores}"),
        w,
    )];
    lines.push(resource(
        "CPU",
        machine.and_then(|m| m.cpu_percent),
        w,
        data.usage_display_used,
    ));
    lines.push(resource(
        "RAM",
        machine.and_then(|m| used_ratio(m.memory_total_bytes, m.memory_available_bytes)),
        w,
        data.usage_display_used,
    ));
    lines.push(resource(
        "Disk",
        machine.and_then(|m| used_ratio(m.disk_total_bytes, m.disk_available_bytes)),
        w,
        data.usage_display_used,
    ));
    let total = machine.and_then(|m| m.memory_total_bytes);
    let used = total
        .zip(machine.and_then(|m| m.memory_available_bytes))
        .and_then(|(t, a)| t.checked_sub(a));
    lines.push(fit(
        Line::from(vec![
            frame::dim("RAM "),
            Span::styled(
                format!("{}/{} GiB", bytes(used), bytes(total)),
                value_style(),
            ),
            frame::dim(" · disk "),
            Span::styled(
                format!(
                    "{} GiB",
                    bytes(machine.and_then(|m| m.disk_available_bytes))
                ),
                value_style(),
            ),
            frame::dim(" free"),
        ]),
        w,
    ));
    let state = status(data, info).to_string();
    lines.push(fit(
        Line::from(vec![
            frame::dim("Connection: "),
            Span::styled(clean(&state), state_style(&state)),
        ]),
        w,
    ));
    let age = info
        .last_success
        .map(|t| format!("{} ago", elapsed(t)))
        .unwrap_or_else(|| "never".into());
    let probe = info
        .probe_duration_ms
        .map(|v| format!("{v}ms"))
        .unwrap_or_else(|| "n/a".into());
    lines.push(fit(
        Line::from(vec![
            frame::dim("Updated "),
            Span::styled(age, value_style()),
        ]),
        w,
    ));
    lines.push(kv(
        "Session: ",
        if data.cloud_working {
            "Working"
        } else {
            "Idle"
        },
        w,
    ));
    let uptime = machine
        .and_then(|m| m.uptime_secs)
        .map(duration)
        .unwrap_or_else(|| "unavailable".into());
    lines.push(fit(
        Line::from(vec![
            frame::dim("Uptime "),
            Span::styled(uptime, value_style()),
            frame::dim(" · attached "),
            Span::styled(elapsed(info.started_at), value_style()),
        ]),
        w,
    ));
    lines.push(kv("Sleep: ", "policy unavailable", w));
    lines.push(fit(Line::from(frame::label("Workspace")), w));
    lines.push(path_row("Cloud: ", &info.remote_dir, w));
    lines.push(path_row(
        if info.local_is_source {
            "Local (source): "
        } else {
            "Local: "
        },
        info.local_dir.as_deref().unwrap_or("unavailable"),
        w,
    ));
    lines.push(kv(
        "Transferred: ",
        info.last_transfer_at
            .as_deref()
            .map(transfer_time)
            .unwrap_or_else(|| "unknown".into()),
        w,
    ));
    Framed::body(lines)
        .title(frame::label("Cloud VM"))
        .footer(frame::dim(format!("probe {probe}")))
}

#[cfg(test)]
#[path = "info_widget_cloud_tests.rs"]
mod tests;
