// Purpose: Build four status rows and a progress summary from pipeline steps or the current activity state.
// Invariants: Prefer explicit pipeline results and progress. Respect the animation policy when choosing a running marker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_memory_pipeline.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// └── crates/jcode-tui/src/tui/info_widget_memory_render.rs
use super::{MemoryActivity, MemoryState, PipelineState, StepResult, StepStatus, text::clip};
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthStr;

fn render_memory_pipeline_lines(pipeline: &PipelineState, max_width: usize) -> Vec<Line<'static>> {
    vec![
        render_memory_step_line(
            "╭ ",
            "Load memories",
            &pipeline.search,
            memory_step_detail(
                "search",
                &pipeline.search,
                pipeline.search_result.as_ref(),
                None,
            ),
            max_width,
        ),
        render_memory_step_line(
            "├ ",
            "Jev relevance",
            &pipeline.verify,
            memory_step_detail(
                "verify",
                &pipeline.verify,
                pipeline.verify_result.as_ref(),
                pipeline.verify_progress,
            ),
            max_width,
        ),
        render_memory_step_line(
            "├ ",
            "Inject context",
            &pipeline.inject,
            memory_step_detail(
                "inject",
                &pipeline.inject,
                pipeline.inject_result.as_ref(),
                None,
            ),
            max_width,
        ),
        render_memory_step_line(
            "╰ ",
            "Update memory",
            &pipeline.maintain,
            memory_step_detail(
                "maintain",
                &pipeline.maintain,
                pipeline.maintain_result.as_ref(),
                None,
            ),
            max_width,
        ),
    ]
}

pub(super) fn render_memory_pipeline_display_lines(
    activity: &MemoryActivity,
    max_width: usize,
) -> Vec<Line<'static>> {
    if let Some(pipeline) = &activity.pipeline {
        return render_memory_pipeline_lines(pipeline, max_width);
    }

    let (search, verify, inject, maintain, verify_progress) =
        fallback_pipeline_statuses(&activity.state);

    vec![
        render_memory_step_line(
            "╭ ",
            "Load memories",
            &search,
            memory_step_detail("search", &search, None, None),
            max_width,
        ),
        render_memory_step_line(
            "├ ",
            "Jev relevance",
            &verify,
            memory_step_detail("verify", &verify, None, verify_progress),
            max_width,
        ),
        render_memory_step_line(
            "├ ",
            "Inject context",
            &inject,
            memory_step_detail("inject", &inject, None, None),
            max_width,
        ),
        render_memory_step_line(
            "╰ ",
            "Update memory",
            &maintain,
            memory_step_detail("maintain", &maintain, None, None),
            max_width,
        ),
    ]
}

fn fallback_pipeline_statuses(
    state: &MemoryState,
) -> (
    StepStatus,
    StepStatus,
    StepStatus,
    StepStatus,
    Option<(usize, usize)>,
) {
    match state {
        MemoryState::Idle => (
            StepStatus::Pending,
            StepStatus::Pending,
            StepStatus::Pending,
            StepStatus::Pending,
            None,
        ),
        MemoryState::Embedding => (
            StepStatus::Running,
            StepStatus::Pending,
            StepStatus::Pending,
            StepStatus::Pending,
            None,
        ),
        MemoryState::SidecarChecking { count } => (
            StepStatus::Done,
            StepStatus::Running,
            StepStatus::Pending,
            StepStatus::Pending,
            Some((0, *count)),
        ),
        MemoryState::FoundRelevant { .. } => (
            StepStatus::Done,
            StepStatus::Done,
            StepStatus::Running,
            StepStatus::Pending,
            None,
        ),
        MemoryState::Extracting { .. } | MemoryState::Maintaining { .. } => (
            StepStatus::Done,
            StepStatus::Done,
            StepStatus::Done,
            StepStatus::Running,
            None,
        ),
        MemoryState::ToolAction { .. } => (
            StepStatus::Pending,
            StepStatus::Pending,
            StepStatus::Pending,
            StepStatus::Running,
            None,
        ),
    }
}

fn render_memory_step_line(
    prefix: &'static str,
    label: &'static str,
    status: &StepStatus,
    detail: Option<String>,
    max_width: usize,
) -> Line<'static> {
    let (marker, marker_color, label_color, detail_color, fallback) = match status {
        StepStatus::Pending => (
            "·",
            rgb(100, 100, 110),
            rgb(140, 140, 150),
            rgb(120, 120, 130),
            Some("waiting"),
        ),
        StepStatus::Running => (
            current_memory_spinner_frame(),
            rgb(255, 200, 100),
            rgb(220, 220, 230),
            rgb(255, 200, 100),
            Some("running"),
        ),
        StepStatus::Done => (
            "✓",
            rgb(100, 200, 100),
            rgb(180, 180, 190),
            rgb(160, 160, 170),
            Some("done"),
        ),
        StepStatus::Error => (
            "!",
            rgb(255, 100, 100),
            rgb(220, 180, 180),
            rgb(255, 140, 140),
            Some("failed"),
        ),
        StepStatus::Skipped => (
            "-",
            rgb(100, 100, 110),
            rgb(120, 120, 130),
            rgb(120, 120, 130),
            Some("skipped"),
        ),
    };

    let detail = detail
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| fallback.unwrap_or("").to_string());
    let available = max_width
        .saturating_sub(UnicodeWidthStr::width(prefix))
        .saturating_sub(UnicodeWidthStr::width(marker))
        .saturating_sub(label.chars().count() + 4);
    let rail_color = if matches!(status, StepStatus::Running) {
        rgb(255, 200, 100)
    } else {
        rgb(80, 80, 92)
    };

    Line::from(vec![
        Span::styled(prefix.to_string(), Style::default().fg(rail_color)),
        Span::styled(format!("{} ", marker), Style::default().fg(marker_color)),
        Span::styled(
            label.to_string(),
            if matches!(status, StepStatus::Running | StepStatus::Done) {
                Style::default().fg(label_color).bold()
            } else {
                Style::default().fg(label_color)
            },
        ),
        Span::styled("  ", Style::default().fg(rgb(100, 100, 110))),
        Span::styled(clip(&detail, available), Style::default().fg(detail_color)),
    ])
}

fn current_memory_spinner_frame() -> &'static str {
    if !crate::perf::tui_policy().enable_decorative_animations {
        return "•";
    }

    const FRAMES: [&str; 4] = ["/", "-", "\\", "|"];
    let frame = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_millis() / 120) as usize)
        .unwrap_or(0);
    FRAMES[frame % FRAMES.len()]
}

fn memory_step_detail(
    step: &str,
    status: &StepStatus,
    result: Option<&StepResult>,
    progress: Option<(usize, usize)>,
) -> Option<String> {
    match status {
        StepStatus::Running => progress.map(|(done, total)| format!("{done}/{total}")),
        StepStatus::Done | StepStatus::Error => result.and_then(|res| {
            let summary = res.summary.trim();
            if summary.is_empty() {
                None
            } else {
                Some(match step {
                    "search" if summary.ends_with("hits") => summary.replace("hits", "found"),
                    _ => summary.to_string(),
                })
            }
        }),
        StepStatus::Pending | StepStatus::Skipped => None,
    }
}

pub(super) fn memory_pipeline_progress_summary(pipeline: &PipelineState) -> String {
    let completed = [
        &pipeline.search,
        &pipeline.verify,
        &pipeline.inject,
        &pipeline.maintain,
    ]
    .into_iter()
    .filter(|status| matches!(status, StepStatus::Done))
    .count();

    let active = [
        ("search", &pipeline.search, None),
        ("verify", &pipeline.verify, pipeline.verify_progress),
        ("inject", &pipeline.inject, None),
        ("update", &pipeline.maintain, None),
    ]
    .into_iter()
    .find_map(|(name, status, progress)| match status {
        StepStatus::Running => Some(if let Some((done, total)) = progress {
            format!("{} {}/{}", name, done, total)
        } else {
            name.to_string()
        }),
        StepStatus::Error => Some(format!("{} failed", name)),
        _ => None,
    });

    if let Some(active) = active {
        format!("{}/4 done · {}", completed, active)
    } else {
        format!("{}/4 done", completed)
    }
}
