// Purpose: Build shared progress rows for standalone background cards and compact overview sections.
// Invariants: Prefer detailed task rows over legacy names. Cap standalone lists at six and compact lists at three before reporting overflow.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_background_tests.rs
// └── crates/jcode-tui/src/tui/info_widget_content.rs
use super::frame::{self, Framed};
use super::{
    BackgroundInfo, InfoWidgetData,
    text::{clip, truncate_task_label},
};

use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

/// Border layout: `⏳ Background · 3 running` top-left, one compact row per
/// task (status glyph, label, progress bar, percent) in the body, `+N more`
/// bottom-left.
pub(super) fn render_background_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.background_info else {
        return Framed::default();
    };
    let Some(summary) = background_summary(info) else {
        return Framed::default();
    };
    if inner.width == 0 || inner.height == 0 {
        return Framed::default();
    }
    let max_rows = (inner.height as usize).clamp(1, WIDGET_MAX_TASK_ROWS);
    let (mut rows, hidden) = background_task_rows(info, inner.width as usize, "", max_rows);
    if rows.is_empty() {
        rows.push(Line::from(frame::dim("Awaiting task details")));
    }
    let mut framed = Framed::body(rows).title(Line::from(vec![
        Span::styled("⏳ ", Style::default().fg(rgb(180, 140, 255))),
        frame::label(summary),
    ]));
    if hidden > 0 {
        framed = framed.footer(frame::more(hidden));
    } else {
        // Percent alone cannot distinguish a completed task from one still
        // running at 100%, so explain the status glyphs rather than repeat
        // the running count in the title or the percentages in the rows.
        let has_completed = info
            .rows
            .iter()
            .any(|row| row.status == crate::tui::BackgroundTaskRowStatus::Completed);
        let has_running = info
            .rows
            .iter()
            .any(|row| row.status == crate::tui::BackgroundTaskRowStatus::Running)
            || !info.running_tasks.is_empty();
        let legend = if has_completed && has_running {
            "◌ running · ✓ complete"
        } else if has_completed {
            "✓ complete"
        } else if has_running {
            "◌ running"
        } else if !info.rows.is_empty() {
            "✗ failed"
        } else {
            "this session"
        };
        framed = framed.footer(frame::dim(legend));
    }
    framed
}

pub(super) fn render_background_compact(info: &BackgroundInfo, width: usize) -> Vec<Line<'static>> {
    render_background_lines(info, width)
}

fn render_background_lines(info: &BackgroundInfo, width: usize) -> Vec<Line<'static>> {
    let Some(summary) = background_summary(info) else {
        return Vec::new();
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("⏳ ", Style::default().fg(rgb(180, 140, 255))),
        Span::styled(summary, Style::default().fg(rgb(160, 160, 170))),
    ])];
    let (rows, hidden) = background_task_rows(info, width, "  ", COMPACT_MAX_TASK_ROWS);
    lines.extend(rows);
    if hidden > 0 {
        lines.push(Line::from(vec![
            Span::styled("   ", Style::default().fg(rgb(100, 100, 110))),
            Span::styled(
                format!("+{} more", hidden),
                Style::default().fg(rgb(140, 140, 150)),
            ),
        ]));
    }
    lines
}

/// Most task rows the standalone widget lists before `+N more`.
const WIDGET_MAX_TASK_ROWS: usize = 6;

/// Most task rows the compact (Overview) form lists before `+N more`.
const COMPACT_MAX_TASK_ROWS: usize = 3;

/// Task rows plus how many were left out. Prefers the session-scoped
/// `rows` (which carry status and percent). Falls back to plain running task
/// names when only the process-local manager knows about tasks.
fn background_task_rows(
    info: &BackgroundInfo,
    width: usize,
    indent: &'static str,
    max_rows: usize,
) -> (Vec<Line<'static>>, usize) {
    let row_width = width.saturating_sub(UnicodeWidthStr::width(indent)).max(12);
    if !info.rows.is_empty() {
        // Most recently active task first.
        let total = info.rows.len();
        let shown = total.min(max_rows);
        let lines = info
            .rows
            .iter()
            .rev()
            .take(shown)
            .map(|task| {
                let mut line = background_task_row_line(task, row_width);
                if !indent.is_empty() {
                    line.spans.insert(0, Span::raw(indent));
                }
                line
            })
            .collect();
        return (lines, total - shown);
    }

    let mut lines = Vec::new();
    let shown = info.running_tasks.len().min(max_rows);
    for (index, task) in info.running_tasks.iter().take(shown).enumerate() {
        let detail = if index == 0 {
            info.progress_detail.as_deref()
        } else {
            None
        };
        let row_text = if let Some(detail) = detail {
            clip(
                &format!("{} · {}", task, detail),
                row_width.saturating_sub(2),
            )
        } else {
            clip(task, row_width.saturating_sub(2))
        };
        lines.push(Line::from(vec![
            Span::raw(indent),
            Span::styled("◌ ", Style::default().fg(rgb(180, 140, 255))),
            Span::styled(row_text, Style::default().fg(rgb(180, 180, 190))),
        ]));
    }

    (lines, info.running_tasks.len().saturating_sub(shown))
}

/// One task row: `◌ cargo test  ━━╺─── 42%`. Completed tasks show `✓` with a
/// full bar, failed tasks `×` with `failed`.
pub(crate) fn background_task_row_line(
    task: &crate::tui::BackgroundTaskRow,
    width: usize,
) -> Line<'static> {
    use crate::tui::BackgroundTaskRowStatus as Status;
    const BAR_WIDTH: usize = 6;
    let dim = rgb(110, 110, 120);
    let (icon, task_color, percent) = match task.status {
        Status::Running => (
            "◌",
            rgb(180, 140, 255),
            task.percent.unwrap_or(0.0).clamp(0.0, 100.0),
        ),
        Status::Completed => ("✓", Color::Green, 100.0),
        Status::Failed => (
            "×",
            Color::Red,
            task.percent.unwrap_or(0.0).clamp(0.0, 100.0),
        ),
    };
    let status_label = if task.status == Status::Failed {
        "failed".to_string()
    } else {
        format!("{}%", percent.round() as u8)
    };
    let filled = ((percent / 100.0) * BAR_WIDTH as f32).round() as usize;
    let (active_bar, remaining_bar) = if task.status == Status::Failed {
        (
            "━".repeat(filled.min(BAR_WIDTH)),
            "─".repeat(BAR_WIDTH.saturating_sub(filled)),
        )
    } else if filled >= BAR_WIDTH {
        ("━".repeat(BAR_WIDTH), String::new())
    } else {
        (
            format!("{}╺", "━".repeat(filled)),
            "─".repeat(BAR_WIDTH.saturating_sub(filled + 1)),
        )
    };

    // icon + space + label + two spaces + bar + space + status
    let fixed_width = UnicodeWidthStr::width(
        format!("◌   {}{} {}", active_bar, remaining_bar, status_label).as_str(),
    );
    let max_label_width = width.saturating_sub(fixed_width).max(1);
    let label = truncate_task_label(&task.label, max_label_width);

    Line::from(vec![
        Span::styled(icon, Style::default().fg(task_color)),
        Span::raw(" "),
        Span::styled(label, Style::default().fg(rgb(190, 190, 200))),
        Span::raw("  "),
        Span::styled(active_bar, Style::default().fg(task_color)),
        Span::styled(remaining_bar, Style::default().fg(dim)),
        Span::styled(format!(" {}", status_label), Style::default().fg(dim)),
    ])
}

fn background_summary(info: &BackgroundInfo) -> Option<String> {
    if !info.has_content() {
        return None;
    }
    let running = if info.rows.is_empty() {
        info.running_count
    } else {
        info.rows
            .iter()
            .filter(|row| row.status == crate::tui::BackgroundTaskRowStatus::Running)
            .count()
    };
    if running == 0 {
        return Some("Background".to_string());
    }
    Some(format!("Background · {} running", running))
}

#[cfg(test)]
mod substantive_footer_tests {
    use super::super::{
        SwarmInfo,
        swarm::{dock_activity, render_swarm_dock, render_swarm_widget},
    };
    use super::*;
    use crate::protocol::SwarmMemberStatus;

    fn member(name: &str, status: &str) -> SwarmMemberStatus {
        serde_json::from_value(serde_json::json!({
            "session_id": name,
            "friendly_name": name,
            "status": status
        }))
        .unwrap()
    }

    #[test]
    fn swarm_no_overflow_moves_clients_to_footer() {
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                session_count: 2,
                client_count: Some(3),
                session_names: vec!["one".into(), "two".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_swarm_widget(&data, Rect::new(0, 0, 40, 2));
        assert_eq!(rendered.lines.len(), 2);
        assert_eq!(rendered.footer_right.unwrap().to_string(), "3 clients");
        assert!(!rendered.title.unwrap().to_string().contains("3c"));
    }

    #[test]
    fn swarm_unnamed_sessions_keep_body_and_scope_footer() {
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                session_count: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_swarm_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(rendered.lines.len(), 1);
        assert_eq!(rendered.footer.unwrap().to_string(), "same folder");
    }

    #[test]
    fn dock_no_overflow_preserves_headline_and_adds_scope() {
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                managed_members: vec![member("one", "running"), member("two", "completed")],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_swarm_widget(&data, Rect::new(0, 0, 40, 2));
        assert_eq!(rendered.lines.len(), 2);
        assert_eq!(rendered.title.unwrap().to_string(), "🐝 1/2 active");
        assert_eq!(rendered.footer.unwrap().to_string(), "spawned here");
        let clipped = render_swarm_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(clipped.lines.len(), 1);
        assert!(clipped.footer.unwrap().to_string().contains("+1 more"));
    }

    #[test]
    fn dock_wait_has_clock_and_reason_instead_of_false_quiet_alert() {
        let mut worker = member("one", "running");
        worker.runtime.wait_reason = Some("Waiting for build".into());
        worker.runtime.wait_age_secs = Some(180);
        worker.runtime.activity_age_secs = Some(300);
        assert_eq!(dock_activity(&worker), "Waiting for build · 3m");
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                managed_members: vec![worker],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_swarm_widget(&data, Rect::new(0, 0, 80, 2));
        let text = rendered
            .lines
            .iter()
            .map(|line| line.to_string())
            .collect::<String>();
        assert!(text.contains('◷'), "{text}");
        assert!(text.contains("Waiting for build"), "{text}");
        assert!(!text.contains("quiet"), "{text}");
    }

    #[test]
    fn background_no_overflow_explains_completion_glyph() {
        let data = InfoWidgetData {
            background_info: Some(BackgroundInfo {
                rows: vec![crate::tui::BackgroundTaskRow {
                    task_id: "task".into(),
                    label: "build".into(),
                    percent: Some(100.0),
                    status: crate::tui::BackgroundTaskRowStatus::Completed,
                    completed_at: Some(std::time::Instant::now()),
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_background_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(rendered.lines.len(), 1);
        assert_eq!(rendered.footer.unwrap().to_string(), "✓ complete");
    }

    #[test]
    fn dock_output_footer_requires_complete_representable_roster_counts() {
        for (first, second, expected) in [
            (Some(12_000), None, "1 client"),
            (Some(u64::MAX), Some(1), "1 client"),
            (Some(0), Some(0), "0 out"),
        ] {
            let mut info = SwarmInfo {
                managed_members: vec![member("one", "running"), member("two", "completed")],
                client_count: Some(1),
                ..Default::default()
            };
            info.managed_members[0].runtime.output_tokens = first;
            info.managed_members[1].runtime.output_tokens = second;
            let rendered = render_swarm_dock(&info, Rect::new(0, 0, 40, 2));
            assert_eq!(rendered.footer.unwrap().to_string(), expected);
        }
    }

    #[test]
    fn dock_output_footer_does_not_repeat_headline_or_rows() {
        let mut worker = member("one", "running");
        worker.runtime.output_tokens = Some(12_000);
        let data = InfoWidgetData {
            swarm_info: Some(SwarmInfo {
                managed_members: vec![worker],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_swarm_widget(&data, Rect::new(0, 0, 40, 2));
        let footer = rendered.footer.unwrap().to_string();
        assert_eq!(footer, "12K out");
        assert!(!rendered.title.unwrap().to_string().contains("12K"));
        assert!(
            rendered
                .lines
                .iter()
                .all(|line| !line.to_string().contains("12K"))
        );
    }

    #[test]
    fn background_overflow_keeps_more_and_missing_details_keep_body() {
        let mut data = InfoWidgetData {
            background_info: Some(BackgroundInfo {
                running_count: 2,
                running_tasks: vec!["one".into(), "two".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_background_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(rendered.lines.len(), 1);
        assert!(rendered.footer.unwrap().to_string().contains("+1 more"));
        data.background_info.as_mut().unwrap().running_tasks.clear();
        let rendered = render_background_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(rendered.lines.len(), 1);
        assert_eq!(rendered.footer.unwrap().to_string(), "this session");
    }
}
