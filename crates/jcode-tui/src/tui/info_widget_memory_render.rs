// Purpose: Render memory counts, current activity and recent traces as a framed card or compact and expanded sections.
// Invariants: Keep disabled memory out of overview rows. Show completed idle work for only five seconds and fall back to scope counts when a trace is absent.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_tests.rs
// └── crates/jcode-tui/src/tui/info_widget_tests.rs
use super::memory_pipeline::{
    memory_pipeline_progress_summary, render_memory_pipeline_display_lines,
};
use super::memory_utils::{
    format_event_for_expanded, is_traceworthy_memory_event, memory_active_summary,
    memory_last_trace_summary, memory_state_detail,
};
use super::{
    InfoWidgetData, MemoryActivity, MemoryInfo, MemoryState, PipelineState, StepStatus,
    frame::Framed, text::clip,
};

#[cfg(test)]
use super::{MemoryEvent, MemoryEventKind};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

/// Border layout: `🧠 42 memories` top-left, status badge in the body, and
/// the last trace (or project/global scope counts) on the bottom border.
pub(super) fn render_memory_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.memory_info else {
        return Framed::default();
    };
    if inner.width == 0 || inner.height == 0 {
        return Framed::default();
    }
    if !info.should_render() {
        return Framed::default();
    }

    let mut lines: Vec<Line> = Vec::new();
    let max_width = inner.width as usize;
    let activity = info.activity.as_ref();
    let show_activity = info.should_show_activity();
    let title = render_memory_header_line(info, max_width);
    let footer = activity
        .filter(|_| show_activity)
        .and_then(|activity| render_memory_last_trace_line(activity, max_width))
        .unwrap_or_else(|| {
            Line::from(Span::styled(
                clip(
                    &format!(
                        "{} project · {} global",
                        info.project_count, info.global_count
                    ),
                    max_width,
                ),
                Style::default().fg(rgb(120, 120, 130)),
            ))
        });

    if show_activity && let Some(activity) = activity {
        if lines.len() < inner.height as usize {
            lines.push(render_memory_status_line(activity, max_width));
        }

        if memory_should_render_pipeline(activity) {
            for line in render_memory_pipeline_display_lines(activity, max_width) {
                if lines.len() >= inner.height as usize {
                    break;
                }
                lines.push(line);
            }
        }
    }

    if lines.is_empty() {
        let detail = if !info.by_category.is_empty() {
            format!("{} categories", info.by_category.len())
        } else if info.sidecar_available {
            "sidecar ready".into()
        } else {
            "sidecar offline".into()
        };
        lines.push(Line::from(Span::styled(
            clip(&detail, max_width),
            Style::default().fg(rgb(120, 120, 130)),
        )));
    }
    lines.truncate(inner.height as usize);
    Framed::body(lines).title(title).footer(footer)
}

fn render_memory_header_line(info: &MemoryInfo, max_width: usize) -> Line<'static> {
    let title = memory_count_label(info.total_count);
    Line::from(vec![
        Span::styled("🧠 ", Style::default().fg(rgb(200, 150, 255))),
        Span::styled(
            clip(&title, max_width.saturating_sub(3).max(6)),
            Style::default().fg(rgb(210, 210, 220)).bold(),
        ),
    ])
}

fn memory_count_label(total_count: usize) -> String {
    if total_count == 1 {
        "1 memory".to_string()
    } else {
        format!("{total_count} memories")
    }
}

fn memory_recent_done(activity: &MemoryActivity) -> bool {
    matches!(activity.state, MemoryState::Idle)
        && activity
            .pipeline
            .as_ref()
            .map(PipelineState::is_complete)
            .unwrap_or(false)
        && activity.state_since.elapsed() <= Duration::from_secs(5)
}

fn memory_should_render_pipeline(activity: &MemoryActivity) -> bool {
    if activity.pipeline.is_some() {
        return !matches!(activity.state, MemoryState::Idle) || memory_recent_done(activity);
    }
    activity.is_processing()
}

fn memory_compact_summary(info: &MemoryInfo) -> String {
    if info.disabled {
        return "disabled".to_string();
    }
    if let Some(activity) = info.activity.as_ref() {
        if activity.is_processing() {
            return memory_active_summary(&activity.state)
                .or_else(|| {
                    activity
                        .pipeline
                        .as_ref()
                        .map(memory_pipeline_progress_summary)
                })
                .or_else(|| memory_last_trace_summary(activity))
                .unwrap_or_else(|| "working".to_string());
        }

        if memory_recent_done(activity) {
            return "done".to_string();
        }

        return "idle".to_string();
    }

    "idle".to_string()
}

fn memory_status_badge(activity: Option<&MemoryActivity>) -> (String, Color) {
    let Some(activity) = activity else {
        return ("IDLE".to_string(), rgb(120, 120, 130));
    };

    if let Some(pipeline) = &activity.pipeline {
        let live_step = [
            ("SEARCH", &pipeline.search, rgb(140, 180, 255)),
            ("JEV", &pipeline.verify, rgb(255, 200, 100)),
            ("INJECT", &pipeline.inject, rgb(200, 150, 255)),
            ("UPDATE", &pipeline.maintain, rgb(120, 220, 180)),
        ]
        .into_iter()
        .find(|(_, status, _)| matches!(status, StepStatus::Running | StepStatus::Error));

        if let Some((label, status, color)) = live_step {
            return (
                if matches!(status, StepStatus::Error) {
                    "FAILED".to_string()
                } else {
                    label.to_string()
                },
                if matches!(status, StepStatus::Error) {
                    rgb(255, 100, 100)
                } else {
                    color
                },
            );
        }

        if memory_recent_done(activity) {
            return ("DONE".to_string(), rgb(100, 200, 100));
        }
    }

    match &activity.state {
        MemoryState::Idle => ("IDLE".to_string(), rgb(120, 120, 130)),
        MemoryState::Embedding => ("SEARCH".to_string(), rgb(140, 180, 255)),
        MemoryState::SidecarChecking { .. } => ("JEV".to_string(), rgb(255, 200, 100)),
        MemoryState::FoundRelevant { .. } => ("READY".to_string(), rgb(100, 200, 100)),
        MemoryState::Extracting { .. } => ("SAVE".to_string(), rgb(200, 150, 255)),
        MemoryState::Maintaining { .. } => ("UPDATE".to_string(), rgb(120, 220, 180)),
        MemoryState::ToolAction { .. } => ("TOOL".to_string(), rgb(140, 200, 255)),
    }
}

fn render_memory_status_line(activity: &MemoryActivity, max_width: usize) -> Line<'static> {
    let (_badge, badge_color) = memory_status_badge(Some(activity));
    let summary = memory_state_detail(&activity.state)
        .or_else(|| {
            if memory_should_render_pipeline(activity) {
                activity
                    .pipeline
                    .as_ref()
                    .map(memory_pipeline_progress_summary)
            } else {
                None
            }
        })
        .or_else(|| memory_last_trace_summary(activity))
        .unwrap_or_else(|| "idle".to_string());
    let prefix = if activity.is_processing() {
        "Now: "
    } else {
        "Last: "
    };
    let age = format_age(activity.state_since.elapsed());
    let prefix_width = UnicodeWidthStr::width(prefix);
    let age_width = UnicodeWidthStr::width(age.as_str()) + 3;
    let summary_width = UnicodeWidthStr::width(summary.as_str());
    let show_age = prefix_width + summary_width + age_width <= max_width;
    let available = if show_age {
        max_width.saturating_sub(prefix_width + age_width)
    } else {
        max_width.saturating_sub(prefix_width)
    };

    let mut spans = vec![
        Span::styled(prefix, Style::default().fg(rgb(120, 120, 130))),
        Span::styled(
            clip(&summary, available),
            Style::default().fg(badge_color).bold(),
        ),
    ];

    if show_age {
        spans.push(Span::styled(" · ", Style::default().fg(rgb(90, 90, 100))));
        spans.push(Span::styled(age, Style::default().fg(rgb(120, 120, 130))));
    }

    Line::from(spans)
}

fn render_memory_last_trace_line(
    activity: &MemoryActivity,
    max_width: usize,
) -> Option<Line<'static>> {
    let event = activity
        .recent_events
        .iter()
        .find(|event| is_traceworthy_memory_event(event))?;
    let (icon, text, color) = format_event_for_expanded(event, max_width.saturating_sub(8));
    if text.is_empty() {
        return None;
    }

    Some(Line::from(vec![
        Span::styled("Trace: ", Style::default().fg(rgb(120, 120, 130))),
        Span::styled(format!("{} ", icon), Style::default().fg(color)),
        Span::styled(
            clip(&text, max_width.saturating_sub(7)),
            Style::default().fg(rgb(160, 160, 170)),
        ),
    ]))
}

pub(super) fn render_memory_compact(info: &MemoryInfo, inner_width: u16) -> Vec<Line<'static>> {
    if !info.should_render() {
        return Vec::new();
    }

    let max_width = inner_width.saturating_sub(2) as usize;
    let title = memory_count_label(info.total_count);
    let show_activity = info.should_show_activity();
    let summary = memory_compact_summary(info);

    let title_width = UnicodeWidthStr::width(title.as_str());
    let summary_width = max_width.saturating_sub(title_width + 5);
    let accent = if let Some(activity) = info.activity.as_ref() {
        memory_status_badge(Some(activity)).1
    } else if info.total_count > 0 {
        rgb(160, 160, 170)
    } else {
        rgb(140, 200, 255)
    };

    let mut spans = vec![
        Span::styled("🧠 ", Style::default().fg(rgb(200, 150, 255))),
        Span::styled(title, Style::default().fg(rgb(180, 180, 190)).bold()),
    ];
    if show_activity {
        spans.push(Span::styled(" · ", Style::default().fg(rgb(100, 100, 110))));
        spans.push(Span::styled(
            clip(&summary, summary_width.max(8)),
            Style::default().fg(accent),
        ));
    }

    vec![Line::from(spans)]
}

pub(super) fn render_memory_expanded(info: &MemoryInfo, inner: Rect) -> Vec<Line<'static>> {
    if !info.should_render() {
        return Vec::new();
    }

    let mut lines: Vec<Line> = Vec::new();
    let max_width = inner.width.saturating_sub(2) as usize;
    let show_activity = info.should_show_activity();

    lines.push(render_memory_header_line(info, max_width));
    if show_activity && let Some(activity) = &info.activity {
        lines.push(render_memory_status_line(activity, max_width));
        if memory_should_render_pipeline(activity) {
            lines.extend(render_memory_pipeline_display_lines(activity, max_width));
        }

        if let Some(last_line) = render_memory_last_trace_line(activity, max_width) {
            lines.push(last_line);
        }
    }

    lines.truncate(inner.height as usize);
    lines
}

fn format_age(duration: std::time::Duration) -> String {
    let secs = duration.as_secs();
    if secs < 2 {
        "now".to_string()
    } else if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    }
}

#[cfg(test)]
mod substantive_footer_tests {
    use super::*;

    #[test]
    fn memory_no_trace_uses_scope_counts_and_keeps_body() {
        let data = InfoWidgetData {
            memory_info: Some(MemoryInfo {
                total_count: 7,
                project_count: 4,
                global_count: 3,
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_memory_widget(&data, Rect::new(0, 0, 40, 1));
        assert_eq!(rendered.lines.len(), 1);
        assert_eq!(rendered.lines[0].to_string(), "sidecar offline");
        assert_eq!(rendered.footer.unwrap().to_string(), "4 project · 3 global");
        assert!(rendered.title.unwrap().to_string().contains("7 memories"));
    }

    #[test]
    fn memory_active_no_trace_has_scope_footer_at_narrow_width() {
        let data = InfoWidgetData {
            memory_info: Some(MemoryInfo {
                activity: Some(MemoryActivity {
                    state: MemoryState::Embedding,
                    state_since: std::time::Instant::now(),
                    pipeline: None,
                    recent_events: Vec::new(),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_memory_widget(&data, Rect::new(0, 0, 12, 1));
        assert_eq!(rendered.lines.len(), 1);
        let footer = rendered.footer.unwrap();
        assert!(!footer.to_string().is_empty());
        assert!(footer.width() <= 12);
    }

    #[test]
    fn memory_active_keeps_last_trace_instead_of_scope_fallback() {
        let now = std::time::Instant::now();
        let data = InfoWidgetData {
            memory_info: Some(MemoryInfo {
                total_count: 7,
                project_count: 4,
                global_count: 3,
                activity: Some(MemoryActivity {
                    state: MemoryState::Embedding,
                    state_since: now,
                    pipeline: None,
                    recent_events: vec![MemoryEvent {
                        kind: MemoryEventKind::MemoryInjected {
                            count: 2,
                            prompt_chars: 318,
                            age_ms: 44,
                            preview: "prefers terse answers".into(),
                            items: Vec::new(),
                        },
                        timestamp: now,
                        detail: None,
                    }],
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let rendered = render_memory_widget(&data, Rect::new(0, 0, 60, 1));
        assert_eq!(rendered.lines.len(), 1);
        let footer = rendered.footer.unwrap().to_string();
        assert!(footer.starts_with("Trace: "), "{footer}");
        assert!(!footer.contains("4 project"));
    }
}
