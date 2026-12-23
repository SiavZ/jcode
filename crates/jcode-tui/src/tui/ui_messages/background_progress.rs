// Purpose: Render progress rows of background tasks and swarm operations.
// Invariants: Show a percentage only if the task reported one.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/background_progress.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/parsing.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// └── crates/jcode-tui/src/tui/markdown.rs
use super::*;

fn compact_swarm_operation_label(label: &str) -> String {
    label
        .split_once(" (")
        .map(|(label, _)| label)
        .unwrap_or(label)
        .replace('_', " ")
}

fn compact_swarm_progress_fraction(summary: &str) -> Option<&str> {
    summary.split_whitespace().find(|part| {
        let part = part.trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '/');
        let Some((done, total)) = part.split_once('/') else {
            return false;
        };
        !done.is_empty()
            && !total.is_empty()
            && done.chars().all(|ch| ch.is_ascii_digit())
            && total.chars().all(|ch| ch.is_ascii_digit())
    })
}

pub(super) fn render_compact_swarm_background_progress(
    progress: &ParsedBackgroundTaskProgressNotification,
    width: u16,
) -> Vec<Line<'static>> {
    let label = compact_swarm_operation_label(&crate::message::background_task_display_label(
        &progress.tool_name,
        progress.display_name.as_deref(),
    ));
    let fraction = compact_swarm_progress_fraction(&progress.summary)
        .map(|value| value.trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '/'));
    let text = fraction
        .map(|fraction| format!("● {label} · {fraction}"))
        .unwrap_or_else(|| format!("● {label}"));
    render_compact_swarm_operation_line(&text, width, rgb(255, 214, 120))
}

pub(super) fn render_compact_swarm_background_completion(
    parsed: &ParsedBackgroundTaskNotification,
    width: u16,
) -> Vec<Line<'static>> {
    let label = compact_swarm_operation_label(&crate::message::background_task_display_label(
        &parsed.tool_name,
        parsed.display_name.as_deref(),
    ));
    let (text, color) = if parsed.status.starts_with('✓') {
        (
            format!("✓ {label} · {}", parsed.duration),
            rgb(120, 210, 140),
        )
    } else if parsed.status.starts_with('✗') {
        (
            format!("✗ {label} · failed after {}", parsed.duration),
            rgb(255, 150, 150),
        )
    } else {
        (
            format!("● {label} · {}", parsed.duration),
            rgb(255, 214, 120),
        )
    };
    render_compact_swarm_operation_line(&text, width, color)
}

fn render_compact_swarm_operation_line(text: &str, width: u16, color: Color) -> Vec<Line<'static>> {
    let mut lines = vec![super::truncate_line_with_ellipsis_to_width(
        &Line::from(vec![
            Span::styled("🐝 ", Style::default().fg(rgb(255, 200, 100))),
            Span::styled(text.to_string(), Style::default().fg(color)),
        ]),
        width.max(1) as usize,
    )];
    if markdown::center_code_blocks() {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}

fn progress_summary_without_leading_percent(summary: &str) -> &str {
    if let Some((first, rest)) = summary.split_once(" · ") {
        let first = first.trim();
        if first
            .strip_suffix('%')
            .and_then(|value| value.parse::<f32>().ok())
            .is_some()
        {
            return rest.trim();
        }
    }
    summary.trim()
}

fn render_compact_progress_line(
    progress: &ParsedBackgroundTaskProgressNotification,
    inner_width: usize,
    filled_style: Style,
    empty_style: Style,
    label_style: Style,
    text_style: Style,
) -> Line<'static> {
    let Some(percent) = progress.percent else {
        return super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(progress.summary.clone(), text_style)),
            inner_width,
        );
    };

    let percent = percent.clamp(0.0, 100.0);
    let label = format!("{:>3}%", percent.round() as u32);
    let separator = " · ";
    let summary = progress_summary_without_leading_percent(&progress.summary);
    let fixed_width = 1 + label.width() + separator.width();
    let bar_width = if inner_width >= 56 {
        18
    } else if inner_width >= 40 {
        14
    } else if inner_width >= 28 {
        10
    } else {
        6
    }
    .min(inner_width.saturating_sub(fixed_width).max(1));
    let filled = ((percent / 100.0) * bar_width as f32).round() as usize;
    let filled = filled.min(bar_width);
    let empty = bar_width.saturating_sub(filled);

    let line = Line::from(vec![
        Span::styled("█".repeat(filled), filled_style),
        Span::styled("░".repeat(empty), empty_style),
        Span::styled(" ", label_style),
        Span::styled(label, label_style),
        Span::styled(separator, label_style),
        Span::styled(summary.to_string(), text_style),
    ]);

    super::truncate_line_with_ellipsis_to_width(&line, inner_width)
}

pub(super) fn render_background_task_progress_message(
    progress: &ParsedBackgroundTaskProgressNotification,
    width: u16,
) -> Vec<Line<'static>> {
    let centered = markdown::center_code_blocks();
    let border_color = rgb(255, 193, 94);
    let border_style = Style::default().fg(border_color);
    let label_style = Style::default().fg(dim_color());
    let text_style = Style::default().fg(rgb(255, 241, 214));
    let filled_style = Style::default().fg(rgb(255, 214, 120));
    let empty_style = Style::default().fg(rgb(94, 82, 62));

    let max_box_width = if centered {
        (width.saturating_sub(4) as usize).min(120)
    } else {
        (width.saturating_sub(2) as usize).min(96)
    }
    .max(16);
    let inner_width = max_box_width.saturating_sub(4).max(1);
    let task_label = crate::message::background_task_display_label(
        &progress.tool_name,
        progress.display_name.as_deref(),
    );
    let is_model_refresh =
        progress.task_id == "refresh-model-list" && progress.tool_name == "catalog";
    let title = if is_model_refresh {
        format!("◌ model refresh · {}", task_label)
    } else if progress.tool_name == "swarm" {
        format!("🐝 {} · {}", task_label, progress.task_id)
    } else {
        format!("◌ bg {} · {}", task_label, progress.task_id)
    };

    let mut box_content = vec![render_compact_progress_line(
        progress,
        inner_width,
        filled_style,
        empty_style,
        label_style,
        text_style,
    )];
    if !is_model_refresh {
        let hint = format!(
            "Latest status: bg action=\"status\" task_id=\"{}\"",
            progress.task_id
        );
        box_content.push(super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(hint, label_style)),
            inner_width,
        ));
    }

    let mut lines = render_rounded_box(&title, box_content, max_box_width, border_style);
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}
