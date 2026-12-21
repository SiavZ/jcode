//! Purpose: fit the existing pinned todo and status band to short terminal viewports.
use super::*;

/// Pinned status band: an optional bordered todo card followed by exactly one
/// compact row per relevant background task (unboxed, below the card).
#[derive(Default)]
pub(crate) struct PinnedTodoBand {
    /// Todo rows inside the frame when space permits.
    pub(crate) card: Vec<Line<'static>>,
    pub(super) title: String,
    pub(super) framed: bool,
    /// Index of the expand/collapse control row within `card`.
    pub(super) more_line: Option<usize>,
    pub(super) tasks: Vec<Line<'static>>,
    row_budget: u16,
}

impl PinnedTodoBand {
    pub(super) fn card_height(&self) -> u16 {
        if self.card.is_empty() {
            0
        } else {
            self.card.len() as u16 + if self.framed { 2 } else { 0 }
        }
    }

    pub(crate) fn height(&self) -> u16 {
        self.card_height() + self.tasks.len() as u16
    }
}

pub(super) fn render_pinned_todo_band(frame: &mut Frame, area: Rect, band: PinnedTodoBand) {
    let card_height = band.card_height().min(area.height);
    if card_height > 0 {
        let card_area = Rect {
            height: card_height,
            ..area
        };
        let body = Paragraph::new(band.card);
        if band.framed {
            let border_style = Style::default().fg(super::super::messages::todo_border_color());
            let block = ratatui::widgets::Block::default()
                .borders(ratatui::widgets::Borders::ALL)
                .border_type(ratatui::widgets::BorderType::Rounded)
                .border_style(border_style)
                .padding(ratatui::widgets::Padding::horizontal(1))
                .title(Span::styled(
                    super::super::truncate_line_with_ellipsis_to_width(
                        &Line::raw(band.title),
                        usize::from(area.width.saturating_sub(2)),
                    )
                    .to_string(),
                    border_style.add_modifier(Modifier::BOLD),
                ));
            frame.render_widget(body.block(block), card_area);
        } else {
            frame.render_widget(body, card_area);
        }
    }
    if !band.tasks.is_empty() && area.height > card_height {
        let tasks_area = Rect {
            y: area.y + card_height,
            height: area.height - card_height,
            ..area
        };
        frame.render_widget(Paragraph::new(band.tasks), tasks_area);
    }
}

/// Build the pinned status band. Todos use a frame when the viewport has room;
/// completed tasks are shown briefly as confirmation, while running and failed
/// tasks remain actionable.
pub(crate) fn pinned_todo_band(
    app: &dyn TuiState,
    width: u16,
    viewport_height: u16,
    agent_footer_rows: u16,
) -> PinnedTodoBand {
    let native = app.native_tasks();
    let mut tasks: Vec<_> = app
        .background_task_rows()
        .iter()
        .filter(|task| {
            !["subagent:", "workflow:", "teammate:"]
                .iter()
                .any(|prefix| task.label.starts_with(prefix))
                && !native.iter().any(|native| native.task_id == task.task_id)
        })
        .map(|task| active_background_task_line(task, width))
        .collect();
    if width > 0
        && viewport_height >= 3
        && let Some(status) = app.justrust_status()
    {
        let color = match status.tone {
            crate::tui::justrust_status::Tone::Active => Color::Cyan,
            crate::tui::justrust_status::Tone::Success => Color::Green,
            crate::tui::justrust_status::Tone::Failure => Color::Red,
        };
        let row = if let Some(detail) = status.text.strip_prefix("justrust") {
            Line::from(vec![
                Span::styled(
                    "justrust",
                    Style::default().fg(if status.own_session {
                        Color::Cyan
                    } else {
                        Color::Magenta
                    }),
                ),
                Span::styled(detail.to_string(), Style::default().fg(color)),
            ])
        } else {
            Line::styled(status.text.clone(), Style::default().fg(color))
        };
        tasks.push(super::super::truncate_line_with_ellipsis_to_width(
            &row,
            width as usize,
        ));
    }
    if width > 0
        && viewport_height >= 3
        && let Some(row) = app.sync_wait_ratio_row()
    {
        let label_color = match row.severity {
            crate::tui::sync_wait_ratio::Severity::Warning => Color::Yellow,
            crate::tui::sync_wait_ratio::Severity::High => Color::Red,
        };
        let line = Line::from(vec![
            Span::raw("  "),
            Span::styled(row.label.clone(), Style::default().fg(label_color)),
            Span::styled(row.detail.clone(), Style::default().fg(dim_color())),
        ]);
        tasks.push(super::super::truncate_line_with_ellipsis_to_width(
            &line,
            width as usize,
        ));
    }
    let mut band = pinned_todo_band_for_payload(
        app.pinned_todos_payload(),
        app.pinned_todos_expanded(),
        app.diff_mode(),
        width,
        viewport_height,
        tasks,
        agent_footer_rows,
    );
    if !band.card.is_empty()
        && band.height() < band.row_budget
        && app
            .pinned_todos_payload()
            .and_then(super::super::messages::todo_payload_counts)
            .is_some_and(|(_, total)| total > 0)
        && let Some(row) = app.plan_balance_row()
    {
        let line = Line::from(vec![
            Span::raw("  "),
            Span::styled("Plan bottleneck ", Style::default().fg(Color::Yellow)),
            Span::styled(row.to_owned(), Style::default().fg(dim_color())),
        ]);
        band.tasks.insert(
            0,
            super::super::truncate_line_with_ellipsis_to_width(&line, usize::from(width)),
        );
    }
    band
}

pub(super) fn pinned_todo_band_for_payload(
    payload: Option<&str>,
    expanded: bool,
    diff_mode: crate::config::DiffDisplayMode,
    width: u16,
    viewport_height: u16,
    tasks: Vec<Line<'static>>,
    agent_footer_rows: u16,
) -> PinnedTodoBand {
    if width < 16 || viewport_height < 3 {
        return PinnedTodoBand::default();
    }

    let preview_rows = if crate::config::config().display.prompt_preview {
        if prompt_history_expanded() {
            EXPANDED_PROMPT_PREVIEW_COUNT as u16
        } else {
            2
        }
    } else {
        0
    };
    let available = viewport_height
        .saturating_sub(preview_rows)
        .max(viewport_height.min(3));
    // Keep at least three content rows when adding a frame to a short viewport.
    let framed = usize::from(available) >= tasks.len().saturating_add(5);
    let border_rows = if framed { 2 } else { 0 };
    let inner_width = width.saturating_sub(if framed { 4 } else { 0 });
    let max_body = usize::from(available)
        .saturating_sub(tasks.len())
        .saturating_sub(border_rows);
    let counts = payload.and_then(super::super::messages::todo_payload_counts);
    let title = counts.map_or_else(
        || " Todos ".to_string(),
        |(done, total)| format!(" Todos {done}/{total} "),
    );
    let todo_viewport_height = viewport_height.saturating_add(agent_footer_rows) as usize;
    let budget = if todo_viewport_height <= 3 {
        todo_viewport_height
    } else {
        (todo_viewport_height / 3).clamp(2, 12)
    };
    let content_budget = budget.min(max_body);
    let mut total = 0;
    // Clone and animate only the rows a collapsed band can show. A long plan
    // can have thousands of lanes but the collapsed band shows at most 12.
    let mut card_lines = todo_margins::project_pinned_todo_card(
        payload,
        diff_mode,
        inner_width,
        (!expanded).then_some(content_budget),
        |rows| {
            total = rows.len();
            let keep = if expanded {
                total
            } else {
                total.min(content_budget)
            };
            rows[..keep].to_vec()
        },
    );
    PINNED_TODO_LAST_MAX.store(0, std::sync::atomic::Ordering::Relaxed);
    super::super::messages::animate_lane_spinners(&mut card_lines);

    let mut card: Vec<Line<'static>> = Vec::new();
    let mut more_line = None;
    if expanded && !card_lines.is_empty() {
        // Keep the expanded list bounded so the transcript remains visible.
        let expanded_budget = (todo_viewport_height * 2 / 3)
            .saturating_sub(border_rows)
            .max(content_budget)
            .min(max_body);
        let window = expanded_budget.saturating_sub(1).max(1);
        let total = card_lines.len();
        let max_offset = total.saturating_sub(window);
        let offset = pinned_todo_scroll().min(max_offset);
        PINNED_TODO_LAST_MAX.store(max_offset, std::sync::atomic::Ordering::Relaxed);
        card.extend(card_lines.into_iter().skip(offset).take(window));
        more_line = Some(card.len());
        let label = if max_offset > 0 {
            format!(
                "▴ Collapse todos ({}-{} of {}, scroll)",
                offset + 1,
                (offset + window).min(total),
                total
            )
        } else {
            "▴ Collapse todos".to_string()
        };
        card.push(super::super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(label, Style::default().fg(dim_color()))),
            usize::from(inner_width),
        ));
    } else if total > content_budget {
        let shown = content_budget.saturating_sub(1);
        let hidden = total - shown;
        card.extend(card_lines.into_iter().take(shown));
        more_line = Some(card.len());
        card.push(super::super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(
                format!("… +{} more (todo)", hidden),
                Style::default().fg(dim_color()),
            )),
            usize::from(inner_width),
        ));
    } else {
        card.extend(card_lines);
    }
    card.truncate(max_body);
    if more_line.is_some_and(|line| line >= card.len()) {
        more_line = None;
    }
    if !framed
        && counts.is_some()
        && let Some(first) = card.first_mut()
    {
        first.spans.insert(
            0,
            Span::styled(
                format!("{} · ", title.trim()),
                Style::default()
                    .fg(super::super::messages::todo_border_color())
                    .bold(),
            ),
        );
        *first =
            super::super::truncate_line_with_ellipsis_to_width(first, usize::from(inner_width));
    }
    PinnedTodoBand {
        card,
        title,
        framed,
        more_line,
        tasks,
        row_budget: available,
    }
}

fn active_background_task_line(task: &crate::tui::BackgroundTaskRow, width: u16) -> Line<'static> {
    const BAR_WIDTH: usize = 6;
    let (icon, task_color, percent) = match task.status {
        crate::tui::BackgroundTaskRowStatus::Running => (
            "◌",
            accent_color(),
            task.percent.unwrap_or(0.0).clamp(0.0, 100.0),
        ),
        crate::tui::BackgroundTaskRowStatus::Completed => ("✓", Color::Green, 100.0),
        crate::tui::BackgroundTaskRowStatus::Failed => (
            "×",
            Color::Red,
            task.percent.unwrap_or(0.0).clamp(0.0, 100.0),
        ),
    };
    let rounded_percent = percent.round() as u8;
    let status_label = if task.status == crate::tui::BackgroundTaskRowStatus::Failed {
        "failed".to_string()
    } else {
        format!("{}%", rounded_percent)
    };
    let filled = ((percent / 100.0) * BAR_WIDTH as f32).round() as usize;
    let (active_bar, remaining_bar) = if task.status == crate::tui::BackgroundTaskRowStatus::Failed
    {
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
    let fixed_width = UnicodeWidthStr::width(
        format!("◌ bg   {} {}{}", active_bar, remaining_bar, status_label).as_str(),
    );
    let max_label_width = (width as usize).saturating_sub(fixed_width).max(1);
    let label = truncate_background_task_label(&task.label, max_label_width);
    let line = Line::from(vec![
        Span::styled(icon, Style::default().fg(task_color)),
        Span::styled(" bg ", Style::default().fg(dim_color())),
        Span::raw(label),
        Span::raw("  "),
        Span::styled(active_bar, Style::default().fg(task_color)),
        Span::styled(remaining_bar, Style::default().fg(dim_color())),
        Span::styled(
            format!(" {}", status_label),
            Style::default().fg(dim_color()),
        ),
    ]);
    super::super::truncate_line_with_ellipsis_to_width(&line, usize::from(width))
}

fn truncate_background_task_label(label: &str, max_width: usize) -> String {
    let label = label.replace(['\r', '\n'], " ");
    if UnicodeWidthStr::width(label.as_str()) <= max_width {
        return label;
    }
    if max_width <= 1 {
        return "…".to_string();
    }
    let mut truncated = String::new();
    for ch in label.chars() {
        let candidate = format!("{}{}…", truncated, ch);
        if UnicodeWidthStr::width(candidate.as_str()) > max_width {
            break;
        }
        truncated.push(ch);
    }
    truncated.push('…');
    truncated
}

#[cfg(test)]
mod retained_tests {
    use super::*;
    #[test]
    fn retained_tasks_consume_tiny_todo_body_budget() {
        let band = pinned_todo_band_for_payload(
            Some(r#"{"todos":[{"content":"one","status":"pending"}]}"#),
            true,
            crate::config::DiffDisplayMode::default(),
            16,
            3,
            vec![Line::from("task"); 3],
            0,
        );
        assert!(band.card.is_empty());
        assert!(band.more_line.is_none());
    }
}
