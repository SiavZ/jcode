//! Purpose: keep agent activity beneath the composer, separate from the todo checklist.
use super::*;

pub(super) const MAX_ROWS: usize = 6;

pub(super) fn lines(app: &dyn TuiState, width: u16, max_rows: usize) -> Vec<Line<'static>> {
    if width == 0 || max_rows == 0 {
        return Vec::new();
    }
    let spinner =
        (app.animation_elapsed() * jcode_tui_render::swarm_gallery::STRIP_SPINNER_FPS) as usize;
    let members = app.inline_swarm_members();
    let order = info_widget::swarm_gallery::members_display_order(&members);
    let mut rows: Vec<_> =
        info_widget::swarm_gallery::render_agent_footer_rows(&members, width as usize, spinner)
            .into_iter()
            .zip(order)
            .map(|(row, id)| {
                let running = members.iter().any(|member| {
                    member.session_id == id
                        && jcode_tui_render::swarm_gallery::is_active_status(&member.status)
                });
                (running, row)
            })
            .collect();
    let native = app.native_tasks();
    for task in native {
        rows.push((
            task.is_running(),
            agent_line(&task.description, &task.status, width, spinner),
        ));
    }
    for task in app.background_task_rows().iter().filter(|task| {
        ["subagent:", "workflow:", "teammate:"]
            .iter()
            .any(|prefix| task.label.starts_with(prefix))
            && !native.iter().any(|native| native.task_id == task.task_id)
    }) {
        let status = match task.status {
            crate::tui::BackgroundTaskRowStatus::Running => "running",
            crate::tui::BackgroundTaskRowStatus::Completed => "completed",
            crate::tui::BackgroundTaskRowStatus::Failed => "failed",
        };
        rows.push((
            task.status == crate::tui::BackgroundTaskRowStatus::Running,
            agent_line(
                task.label
                    .split_once(':')
                    .map_or(task.label.as_str(), |(_, label)| label)
                    .trim(),
                status,
                width,
                spinner,
            ),
        ));
    }
    rows.sort_by_key(|(running, _)| !running);
    if rows.len() > max_rows {
        let hidden = rows.len() - max_rows.saturating_sub(1);
        rows.truncate(max_rows.saturating_sub(1));
        rows.push((
            false,
            Line::styled(
                format!("… {hidden} more agents · /tasks"),
                Style::default().fg(dim_color()),
            ),
        ));
    }
    rows.into_iter()
        .map(|(_, mut line)| {
            for span in &mut line.spans {
                span.content = span.content.replace(['\r', '\n'], " ").into();
            }
            truncate_line_with_ellipsis_to_width(&line, width as usize)
        })
        .collect()
}

fn agent_line(label: &str, status: &str, width: u16, spinner: usize) -> Line<'static> {
    let label = crate::tui::dialog::single_line(label);
    let line = Line::from(vec![
        Span::styled(
            format!(
                "  {} ",
                jcode_tui_render::swarm_gallery::status_glyph(status, spinner)
            ),
            Style::default().fg(jcode_tui_render::swarm_gallery::status_accent(status)),
        ),
        Span::raw(label),
        Span::styled(format!(" · {status}"), Style::default().fg(dim_color())),
    ]);
    truncate_line_with_ellipsis_to_width(&line, width as usize)
}
