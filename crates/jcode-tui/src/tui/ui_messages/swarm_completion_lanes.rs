// Purpose: Render completion reports of several swarm agents as lanes.
// Invariants: Return nothing if the report does not have lane structure.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/swarm_completion_lanes.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
use super::*;

/// Interpret only the structured completion envelope, leaving agent-authored
/// markdown (including code blocks and report prose) on the normal path.
pub(super) fn render_completion_lane_body(
    body: &str,
    width: usize,
    prose_color: Color,
) -> Option<Vec<Line<'static>>> {
    render_completion_lanes(body, width, prose_color, false)
}

pub(super) fn render_completion_lanes(
    body: &str,
    width: usize,
    prose_color: Color,
    first_lane_only: bool,
) -> Option<Vec<Line<'static>>> {
    let (intro, rest) = body.split_once("\n\nLane plan:\n")?;
    let (plan, report) = rest.split_once("\n\nFinal response:\n")?;
    if !intro
        .lines()
        .last()
        .is_some_and(|line| line.starts_with("Agent "))
    {
        return None;
    }
    let render = |text: &str| {
        markdown::render_markdown_with_width_and_prose_color(text.trim(), Some(width), prose_color)
    };
    let mut lines = Vec::new();
    let plan_lines: Vec<_> = plan.lines().collect();
    let mut found_lane = false;
    for (index, raw) in plan_lines.iter().enumerate() {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let header = raw
            .strip_prefix("Phase ")
            .and_then(|line| line.split_once(" · ").map(|(_, lane)| lane))
            .unwrap_or(raw);
        if let Some((label, counts)) = header.rsplit_once(": ")
            && let Some(counts) = counts.strip_suffix(" completed")
            && let Some((done, total)) = counts.split_once('/')
            && let (Ok(done), Ok(total)) = (done.parse::<usize>(), total.parse::<usize>())
        {
            found_lane = true;
            let active = plan_lines[index + 1..]
                .iter()
                .take_while(|line| line.trim().is_empty() || line.trim().starts_with("- ["))
                .filter(|line| line.trim().starts_with("- [in_progress]"))
                .count();
            let label = if first_lane_only {
                format!("{label} {done}/{total}")
            } else {
                label.to_string()
            };
            let label_width = width.saturating_sub(total.min(12).saturating_add(2));
            let mut spans = super::truncate_line_with_ellipsis_to_width(
                &Line::from(Span::styled(
                    label.to_string(),
                    Style::default().fg(todo_group_color()).bold(),
                )),
                label_width,
            )
            .spans;
            spans.push(Span::raw("  "));
            let used: usize = spans.iter().map(|span| span.content.width()).sum();
            push_todo_count_pips(
                &mut spans,
                done.min(total),
                active.min(total.saturating_sub(done)),
                0,
                total,
                width.saturating_sub(used),
            );
            lines.push(super::truncate_line_with_ellipsis_to_width(
                &Line::from(spans),
                width,
            ));
            if first_lane_only {
                return Some(lines);
            }
        } else if let Some(task) = raw
            .strip_prefix("- [")
            .and_then(|line| line.split_once("] "))
        {
            let (status, text) = task;
            let mut spans = Vec::new();
            push_todo_count_pips(
                &mut spans,
                usize::from(status == "completed"),
                usize::from(status == "in_progress"),
                0,
                1,
                1,
            );
            spans.push(Span::styled(
                format!(" {text}"),
                Style::default().fg(prose_color),
            ));
            lines.push(super::truncate_line_with_ellipsis_to_width(
                &Line::from(spans),
                width,
            ));
        } else {
            lines.extend(render(raw));
        }
    }
    if !found_lane {
        return None;
    }
    if report.trim() == "No report captured."
        || report.trim() == "No final assistant response was captured."
    {
        lines.push(Line::from(Span::styled(
            "No report captured.",
            Style::default()
                .fg(jcode_tui_style::role_color(jcode_tui_style::Role::Dim))
                .dim(),
        )));
    } else {
        lines.extend(render(report));
    }
    Some(lines)
}
