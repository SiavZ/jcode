// Purpose: Measure widget bodies, dispatch text cards and compose overview sections in display order.
// Invariants: Count borders separately. Measure text from settled rows and keep image, map and paged drawing out of the text dispatcher.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-workspace/src/workspace_map_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage_bars.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/row_layout.rs
use super::cache_render::render_kv_cache_widget;
use super::commits::render_commits_widget;
use super::frame::{self, Framed};
use super::git::{changes_has_data, render_changes_framed, render_git_widget};
use super::memory_render::{render_memory_compact, render_memory_expanded, render_memory_widget};
use super::model::{render_model_info, render_model_widget};
use super::swarm::render_swarm_widget;
use super::swarm_background::{render_background_compact, render_background_widget};
use super::text::clip;
use super::tips::render_tips_widget;
use super::usage_render::{render_usage_widget, startup_usage_lines};
use super::{InfoWidgetData, WidgetKind, render_usage_limit_bar};
use crate::ambient::AmbientStatus;
use crate::tui::{
    color_support::rgb,
    info_widget_overview::{InfoPageKind, compute_page_layout},
};
use ratatui::prelude::*;

/// Calculate the height needed for a specific widget type
pub(crate) fn calculate_widget_height(
    kind: WidgetKind,
    data: &InfoWidgetData,
    width: u16,
    max_height: u16,
) -> u16 {
    let inner_width = width.saturating_sub(2) as usize;
    let border_height = 2u16;

    let content_height = match kind {
        WidgetKind::WorkspaceMap => {
            if data.workspace_rows.is_empty() {
                return 0;
            }
            let (_preferred_w, preferred_h) =
                crate::tui::workspace_map_widget::preferred_size(&data.workspace_rows);
            preferred_h.min(max_height.saturating_sub(border_height))
        }
        WidgetKind::Overview => {
            let mut overview = data.clone();
            // Keep memory in its own widget so graph rendering stays focused.
            overview.memory_info = None;
            let inner_h = max_height.saturating_sub(border_height);
            let layout = compute_page_layout(&overview, inner_width, inner_h);
            if layout.max_page_height == 0 {
                // Taller than the pocket even as a compact page. Rather than
                // dropping the Overview (and with it usage limits and changes,
                // which it merges in place of their own widgets), take the
                // pocket and let the renderer truncate the compact page. The
                // sections are ordered by importance, so the tail is what goes.
                let full = compute_page_layout(&overview, inner_width, u16::MAX);
                if full.max_page_height == 0
                    || inner_h
                        < WidgetKind::Overview
                            .min_height()
                            .saturating_sub(border_height)
                {
                    return 0;
                }
                return max_height;
            }
            layout.max_page_height
        }
        WidgetKind::Diagrams => {
            if data.diagrams.is_empty() {
                return 0;
            }
            // Use the full available height so the image fills the panel
            max_height.saturating_sub(border_height)
        }
        // Text widgets: the height is whatever the body actually renders at
        // the full available height, so estimate and render can never drift.
        _ => {
            // Rendering is permissive (e.g. the swarm widget still draws a
            // session list), but layout only admits widgets with data.
            if !data.has_data_for(kind) {
                return 0;
            }
            let inner = Rect::new(
                0,
                0,
                width.saturating_sub(2),
                max_height.saturating_sub(border_height),
            );
            let framed = render_widget_content(kind, data, inner);
            if framed.is_empty() {
                return 0;
            }
            framed.lines.len() as u16
        }
    };

    let total = content_height + border_height;
    total.min(max_height)
}

/// Render content for a specific widget type: body rows plus border text.
pub(super) fn render_widget_content(
    kind: WidgetKind,
    data: &InfoWidgetData,
    inner: Rect,
) -> Framed {
    let framed = match kind {
        // Image/map/paged widgets are handled specially in render_single_widget.
        WidgetKind::Diagrams | WidgetKind::WorkspaceMap | WidgetKind::Overview => {
            return Framed::default();
        }
        WidgetKind::MemoryActivity => render_memory_widget(data, inner),
        WidgetKind::SwarmStatus => render_swarm_widget(data, inner),
        WidgetKind::BackgroundTasks => render_background_widget(data, inner),
        WidgetKind::Compaction => render_compaction_widget(data, inner),
        WidgetKind::AmbientMode => render_ambient_widget(data, inner),
        WidgetKind::UsageLimits
            if crate::tui::info_widget_overview::startup_usage_pending(data) =>
        {
            Framed::body(
                startup_usage_lines(inner.width)
                    .into_iter()
                    .skip(1)
                    .collect(),
            )
            .title(frame::label("OpenAI limits"))
            .footer(frame::dim("first snapshot"))
        }
        WidgetKind::UsageLimits => render_usage_widget(data, inner),
        WidgetKind::KvCache => render_kv_cache_widget(data, inner),
        WidgetKind::ModelInfo => render_model_widget(data, inner),
        WidgetKind::Tips => render_tips_widget(inner),
        WidgetKind::GitStatus => render_changes_framed(data, inner),
        WidgetKind::CloudVm => crate::tui::info_widget_cloud::render_cloud_widget(data, inner),
        WidgetKind::CloudDirectories => {
            crate::tui::info_widget_cloud_directories::render_cloud_directories(data, inner)
        }
        WidgetKind::Commits => render_commits_widget(data, inner),
    };
    framed.settle()
}

pub(super) fn render_compaction_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = data.compaction_info.as_ref() else {
        return Framed::default();
    };
    let title_color = if info.is_compacting {
        rgb(255, 220, 140)
    } else {
        rgb(110, 210, 140)
    };
    let status = if info.is_compacting {
        "compacting"
    } else {
        "compacted"
    };
    let summary_tokens = (info.summary_chars / crate::compaction::CHARS_PER_TOKEN)
        .max(usize::from(info.summary_chars > 0));
    let detail = format!(
        "{} old · {} active",
        info.compacted_messages, info.active_messages
    );
    let summary = format!(
        "~{} tok",
        crate::kv_cache_monitor::format_token_count(summary_tokens as u64)
    );
    let footer = if info.mode.trim().is_empty() {
        summary
    } else {
        format!("{summary} · {}", info.mode.trim())
    };
    Framed::body(vec![Line::from(Span::styled(
        clip(&detail, inner.width as usize),
        Style::default().fg(rgb(180, 180, 190)),
    ))])
    .title(Line::from(vec![
        frame::label("Compaction "),
        Span::styled(status, Style::default().fg(title_color).bold()),
    ]))
    .footer(frame::dim(footer))
}

/// Render ambient mode status widget
fn render_ambient_widget(data: &InfoWidgetData, inner: Rect) -> Framed {
    let Some(info) = &data.ambient_info else {
        return Framed::default();
    };
    if !info.show_widget {
        return Framed::default();
    }

    let mut lines: Vec<Line> = Vec::new();
    let dim = rgb(100, 100, 110);
    let label_color = rgb(140, 140, 150);
    let max_w = inner.width.saturating_sub(2) as usize;
    let next_due = if matches!(info.status, AmbientStatus::Disabled) && info.reminder_count > 0 {
        info.next_reminder_wake.as_ref()
    } else {
        info.next_wake.as_ref()
    };
    let budget = info.budget_percent.filter(|pct| pct.is_finite());
    let schedule_in_footer = budget.is_none();
    let last_run_in_footer = schedule_in_footer && next_due.is_none();

    // Status line with icon
    let (icon, status_text, status_color) = match &info.status {
        AmbientStatus::Idle => ("○", "Idle".to_string(), rgb(120, 120, 130)),
        AmbientStatus::Running { detail } => {
            ("●", format!("Running: {}", detail), rgb(100, 200, 100))
        }
        AmbientStatus::Scheduled { .. } => {
            ("◐", "Waiting for next run".to_string(), rgb(140, 180, 255))
        }
        AmbientStatus::Paused { reason } => (
            "⏸",
            format!(
                "Paused: {}",
                clip(reason, inner.width.saturating_sub(12) as usize)
            ),
            rgb(255, 200, 100),
        ),
        AmbientStatus::Disabled if info.reminder_count > 0 => (
            "⏰",
            "Scheduled tasks active".to_string(),
            rgb(140, 180, 255),
        ),
        AmbientStatus::Disabled => ("○", "Not running".to_string(), dim),
    };

    // Status is the headline: it lives on the top border.
    let title = Line::from(vec![
        Span::styled(format!("{} ", icon), Style::default().fg(status_color)),
        Span::styled(status_text, Style::default().fg(rgb(180, 180, 190)).bold()),
    ]);

    // Scheduled tasks count
    let queue_count = if matches!(info.status, AmbientStatus::Disabled) && info.reminder_count > 0 {
        info.reminder_count
    } else {
        info.queue_count
    };
    let queue_preview = if matches!(info.status, AmbientStatus::Disabled) && info.reminder_count > 0
    {
        info.next_reminder_preview.as_ref()
    } else {
        info.next_queue_preview.as_ref()
    };

    if queue_count > 0 {
        let count_text =
            if matches!(info.status, AmbientStatus::Disabled) && info.reminder_count > 0 {
                if queue_count == 1 {
                    "1 scheduled task".to_string()
                } else {
                    format!("{} scheduled tasks", queue_count)
                }
            } else if queue_count == 1 {
                "1 task queued".to_string()
            } else {
                format!("{} tasks queued", queue_count)
            };
        let mut spans = vec![Span::styled(count_text, Style::default().fg(label_color))];
        if let Some(preview) = queue_preview {
            spans.push(Span::styled(
                clip(&format!(" ({})", preview), max_w.saturating_sub(16)),
                Style::default().fg(dim),
            ));
        }
        lines.push(Line::from(spans));
    }

    // Last run
    if let Some(ref ago) = info.last_run_ago {
        let mut spans = if last_run_in_footer {
            Vec::new()
        } else {
            vec![Span::styled(
                format!("Ran {}", ago),
                Style::default().fg(label_color),
            )]
        };
        if let Some(ref summary) = info.last_summary {
            let remaining = if last_run_in_footer {
                max_w
            } else {
                max_w.saturating_sub(4 + ago.len())
            };
            if remaining > 5 {
                spans.push(Span::styled(
                    clip(
                        &if last_run_in_footer {
                            summary.clone()
                        } else {
                            format!(" - {}", summary)
                        },
                        remaining,
                    ),
                    Style::default().fg(dim),
                ));
            }
        }
        if !spans.is_empty() {
            lines.push(Line::from(spans));
        }
    }

    // Next scheduled run
    if let Some(next) = next_due.filter(|_| !schedule_in_footer) {
        let prefix = if matches!(info.status, AmbientStatus::Disabled) && info.reminder_count > 0 {
            "Next scheduled task"
        } else {
            "Next run"
        };
        lines.push(Line::from(vec![Span::styled(
            format!("{} {}", prefix, next),
            Style::default().fg(label_color),
        )]));
    }

    let mut framed = Framed::body(lines).title(title);

    // Budget meter rides the bottom border.
    if let Some(budget) = budget {
        let pct = (budget * 100.0).round().clamp(0.0, 100.0) as u8;
        framed = framed.footer_right(render_usage_limit_bar(
            "budget",
            100 - pct,
            pct,
            None,
            inner.width,
            false,
        ));
    } else if let Some(next) = next_due {
        framed = framed.footer(frame::dim(format!("next {next}")));
    } else if let Some(ago) = &info.last_run_ago {
        framed = framed.footer(frame::dim(format!("ran {ago}")));
    } else {
        framed = framed.footer(frame::dim("no run recorded"));
    }

    framed
}

pub(super) fn render_sections(
    data: &InfoWidgetData,
    inner: Rect,
    focus: Option<InfoPageKind>,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();

    // Keep the selected route visible even while the session is idle.
    lines.extend(render_model_info(data, inner));

    // Memory info
    if let Some(info) = &data.memory_info
        && (info.total_count > 0 || info.activity.is_some())
    {
        if matches!(focus, Some(InfoPageKind::MemoryExpanded)) {
            lines.extend(render_memory_expanded(info, inner));
        } else {
            lines.extend(render_memory_compact(info, inner.width));
        }
    }

    // Background tasks info
    if let Some(info) = &data.background_info
        && info.has_content()
    {
        lines.extend(render_background_compact(info, inner.width as usize));
    }

    // Usage info (subscription limits)
    lines.extend(crate::tui::info_widget_overview::render_overview_usage(
        data,
        inner.width,
    ));

    // Changed files (the detail behind the line's git counts).
    if data.dual_git_info.is_some() || data.git_info.as_ref().is_some_and(changes_has_data) {
        lines.extend(render_git_widget(data, inner));
    }

    lines.extend(crate::tui::info_widget_cloud::render_cloud_summary(
        data,
        inner.width,
    ));
    lines
}
