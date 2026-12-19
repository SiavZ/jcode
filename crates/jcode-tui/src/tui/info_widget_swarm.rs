// Purpose: Render peer summaries or the managed agent dock with activity, selection and overflow details.
// Invariants: Prioritize agents needing attention, preserve wait and message details and cap the managed list at six rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// └── crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
use super::frame::{self, Framed};
use super::{
    InfoWidgetData, SwarmInfo,
    text::{clip, truncate_task_label},
};
use crate::protocol::SwarmMemberStatus;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

pub(super) fn render_swarm_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.swarm_info else {
        return Framed::default();
    };
    if inner.width == 0 || inner.height == 0 {
        return Framed::default();
    }

    // Dock mode: this session manages agents.
    if !info.managed_members.is_empty() {
        return render_swarm_dock(info, inner);
    }

    let title = render_swarm_stats_line(info);
    let mut lines: Vec<Line> = Vec::new();

    if info.members.is_empty()
        && let Some(status) = &info.subagent_status
    {
        lines.push(Line::from(vec![
            Span::styled("▶ ", Style::default().fg(rgb(255, 200, 100))),
            Span::styled(
                clip(status, inner.width.saturating_sub(4) as usize),
                Style::default().fg(rgb(200, 200, 210)),
            ),
        ]));
    }

    let max_names = inner.height.saturating_sub(lines.len() as u16) as usize;
    let max_name_len = inner.width.saturating_sub(6) as usize;
    if !info.members.is_empty() {
        for member in info.members.iter().take(max_names.min(3)) {
            lines.push(swarm_member_line(member, max_name_len));
        }
    } else {
        for name in info.session_names.iter().take(max_names.min(3)) {
            lines.push(render_swarm_name_line(name, max_name_len));
        }
    }

    let listed = if info.members.is_empty() {
        info.session_names.len()
    } else {
        info.members.len()
    };
    let hidden = listed.saturating_sub(max_names.min(3));
    if lines.is_empty() {
        lines.push(Line::from(frame::dim("No named sessions")));
    }
    let mut framed = Framed::body(lines).title(title);
    if hidden > 0 {
        framed = framed.footer(frame::more(hidden));
    }
    if let Some(clients) = info.client_count {
        let noun = if clients == 1 { "client" } else { "clients" };
        framed = framed.footer_right(frame::dim(format!("{clients} {noun}")));
    }
    framed.footer_if_empty(frame::dim("same folder"))
}

fn swarm_member_label(member: &SwarmMemberStatus) -> String {
    member
        .friendly_name
        .clone()
        .unwrap_or_else(|| member.session_id.chars().take(8).collect())
}

fn swarm_status_style(status: &str) -> (Color, &'static str) {
    match status {
        "spawned" => (rgb(140, 140, 150), "○"),
        "ready" => (rgb(120, 180, 120), "●"),
        "running" => (rgb(255, 200, 100), "▶"),
        "blocked" => (rgb(255, 170, 80), "⏸"),
        "failed" => (rgb(255, 100, 100), "✗"),
        "completed" => (rgb(100, 200, 100), "✓"),
        "stopped" => (rgb(140, 140, 150), "■"),
        "crashed" => (rgb(255, 80, 80), "!"),
        _ => (rgb(140, 140, 150), "·"),
    }
}

fn swarm_role_prefix(member: &SwarmMemberStatus) -> &'static str {
    match member.role.as_deref() {
        Some("coordinator") => "★ ",
        _ => "  ",
    }
}

fn swarm_member_line(member: &SwarmMemberStatus, max_width: usize) -> Line<'static> {
    let name = swarm_member_label(member);
    let mut detail = member.detail.clone().unwrap_or_default();
    if !detail.is_empty() {
        detail = format!(" - {}", detail);
    }
    let role_prefix = swarm_role_prefix(member);
    let line_text = clip(&format!("{} {}{}", name, member.status, detail), max_width);
    let (color, icon) = swarm_status_style(&member.status);
    Line::from(vec![
        Span::styled(
            role_prefix.to_string(),
            Style::default().fg(rgb(255, 200, 100)),
        ),
        Span::styled(format!("{} ", icon), Style::default().fg(color)),
        Span::styled(line_text, Style::default().fg(rgb(140, 140, 150))),
    ])
}

fn render_swarm_stats_line(info: &SwarmInfo) -> Line<'static> {
    let mut stats_parts: Vec<Span> =
        vec![Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100)))];

    if info.session_count > 0 {
        stats_parts.push(Span::styled(
            format!("{}s", info.session_count),
            Style::default().fg(rgb(160, 160, 170)),
        ));
    }
    Line::from(stats_parts)
}

fn render_swarm_name_line(name: &str, max_name_len: usize) -> Line<'static> {
    Line::from(vec![
        Span::styled("  · ", Style::default().fg(rgb(100, 100, 110))),
        Span::styled(
            clip(name, max_name_len),
            Style::default().fg(rgb(140, 140, 150)),
        ),
    ])
}

/// Most agents the dock lists before collapsing the rest into the footer.
const DOCK_MAX_ROWS: usize = 6;

fn dock_status_rank(status: &str) -> u8 {
    match status {
        "blocked" | "waiting_network" | "failed" | "crashed" => 0,
        "running" | "streaming" | "thinking" => 1,
        "ready" | "spawned" => 2,
        _ => 3, // completed, done, stopped
    }
}

fn dock_is_finished(status: &str) -> bool {
    dock_status_rank(status) == 3
}

fn dock_is_attention(status: &str) -> bool {
    dock_status_rank(status) == 0
}

/// The dock owns lifecycle health and alerts. Task titles and ordinary live
/// activity belong to the todo lanes, so do not echo them here.
pub(super) fn dock_activity(member: &SwarmMemberStatus) -> String {
    if let Some(note) = super::swarm_members::member_wait_note(member) {
        return note;
    }
    let detail = member.detail.as_deref().unwrap_or_default().trim();
    let is_message = detail.starts_with("DM from ") || detail.starts_with("Cross-swarm DM from ");
    if !dock_is_attention(&member.status) && !is_message {
        if jcode_tui_render::swarm_gallery::is_active_status(&member.status)
            && let Some(age) = member.runtime.activity_age_secs.filter(|age| *age >= 120)
        {
            return format!(
                "quiet {}",
                jcode_tui_render::swarm_gallery::humanize_age(age)
            );
        }
        return member.status.replace('_', " ");
    }
    let nonempty = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let tail = member
        .output_tail
        .as_deref()
        .and_then(|t| t.lines().rev().map(str::trim).find(|l| !l.is_empty()))
        .map(str::to_string);
    let detail = nonempty(&member.detail);
    let task = nonempty(&member.task_label);
    let picked = if dock_is_finished(&member.status) {
        task.or(detail)
    } else if dock_is_attention(&member.status) {
        detail.or(task).or(tail)
    } else {
        detail.or(tail).or(task)
    };
    picked
        .unwrap_or_else(|| member.status.clone())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Swarm dock with agent lifecycle status, activity, and status age.
/// Planning details remain in the transcript rather than the info area.
fn dock_member_label(member: &SwarmMemberStatus) -> String {
    super::swarm_members::member_icon(member).unwrap_or_else(|| swarm_member_label(member))
}

fn render_swarm_dock(info: &SwarmInfo, inner: Rect) -> Framed {
    use jcode_tui_render::swarm_gallery::{humanize_age, status_accent, status_glyph};
    let members = &info.managed_members;
    let width = inner.width as usize;

    let mut order: Vec<&SwarmMemberStatus> = members.iter().collect();
    order.sort_by(|a, b| {
        dock_status_rank(&a.status)
            .cmp(&dock_status_rank(&b.status))
            .then_with(|| {
                let coord = |m: &SwarmMemberStatus| m.role.as_deref() != Some("coordinator");
                coord(a).cmp(&coord(b))
            })
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    let active = members
        .iter()
        .filter(|m| jcode_tui_render::swarm_gallery::is_active_status(&m.status))
        .count();
    let attention = members
        .iter()
        .filter(|m| dock_is_attention(&m.status))
        .count();
    let finished = members
        .iter()
        .filter(|m| dock_is_finished(&m.status))
        .count();

    let rows = (inner.height as usize)
        .clamp(1, DOCK_MAX_ROWS)
        .min(order.len());
    let shown = &order[..rows];

    let name_w = shown
        .iter()
        .map(|m| {
            let star = if m.role.as_deref() == Some("coordinator") {
                2
            } else {
                0
            };
            UnicodeWidthStr::width(dock_member_label(m).as_str()) + star
        })
        .max()
        .unwrap_or(0)
        .min(12);

    let mut lines = Vec::with_capacity(rows);
    for member in shown {
        let display_status = super::swarm_members::member_display_status(member);
        let accent = status_accent(display_status);
        let glyph = status_glyph(display_status, info.spinner_frame);
        let finished = dock_is_finished(&member.status);

        let right = member
            .status_age_secs
            .map(humanize_age)
            .filter(|age| age != "now")
            .unwrap_or_default();

        let star = member.role.as_deref() == Some("coordinator");
        let label_budget = name_w.saturating_sub(if star { 2 } else { 0 });
        let label = truncate_task_label(&dock_member_label(member), label_budget.max(1));
        let label_pad = name_w
            .saturating_sub(UnicodeWidthStr::width(label.as_str()) + if star { 2 } else { 0 });

        // glyph + space + name + gap, then activity, then " right".
        let right_w = UnicodeWidthStr::width(right.as_str());
        let fixed = 2 + name_w + 2 + if right_w > 0 { right_w + 1 } else { 0 };
        let activity_w = width.saturating_sub(fixed);

        let mut spans = vec![Span::styled(
            format!("{glyph} "),
            Style::default().fg(accent),
        )];
        if star {
            spans.push(Span::styled("★ ", Style::default().fg(rgb(255, 200, 100))));
        }
        spans.push(Span::styled(
            format!("{label}{}  ", " ".repeat(label_pad)),
            Style::default().fg(if finished {
                rgb(130, 130, 140)
            } else {
                rgb(210, 210, 220)
            }),
        ));
        let activity = if activity_w >= 4 {
            truncate_task_label(&dock_activity(member), activity_w)
        } else {
            String::new()
        };
        let activity_color = if dock_is_attention(&member.status) {
            rgb(255, 170, 110)
        } else if finished {
            rgb(110, 110, 120)
        } else {
            rgb(160, 160, 170)
        };
        let activity_len = UnicodeWidthStr::width(activity.as_str());
        spans.push(Span::styled(activity, Style::default().fg(activity_color)));
        if right_w > 0 && activity_w >= 4 {
            let pad = activity_w.saturating_sub(activity_len) + 1;
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(right, Style::default().fg(rgb(120, 120, 130))));
        }
        let line = Line::from(spans);
        lines.push(if line.width() <= width {
            line
        } else {
            frame::fit(&line, width).unwrap_or_default()
        });
    }

    let mut title = vec![Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100)))];
    if active > 0 {
        title.push(Span::styled(
            format!("{active}/{} active", members.len()),
            Style::default().fg(rgb(255, 200, 100)),
        ));
    } else if finished == members.len() {
        title.push(Span::styled(
            format!("{finished} done"),
            Style::default().fg(rgb(100, 200, 100)),
        ));
    } else {
        title.push(frame::dim(format!("{} idle", members.len())));
    }
    let mut framed = Framed::body(lines).title(Line::from(title));

    if attention > 0 {
        framed = framed.title_right(Span::styled(
            format!("⚠ {attention}"),
            Style::default().fg(rgb(255, 170, 80)).bold(),
        ));
    }

    let hidden = order.len() - rows;
    if hidden > 0 {
        framed = framed.footer(frame::more(hidden));
    } else {
        let output: Option<u64> = members
            .iter()
            .filter_map(|m| m.runtime.output_tokens)
            .fold(None, |total, n| Some(total.unwrap_or(0).saturating_add(n)));
        let footer = if let Some(output) = output {
            format!(
                "{} out",
                crate::kv_cache_monitor::format_token_count(output)
            )
        } else if let Some(clients) = info.client_count {
            let noun = if clients == 1 { "client" } else { "clients" };
            format!("{clients} {noun}")
        } else {
            "spawned here".into()
        };
        framed = framed.footer(frame::dim(footer));
    }

    framed
}
