// Purpose: Render the todo card, its pinned variant and the blocker rows.
// Invariants: Reuse the cached payload and keep the frame inside the given width.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_details.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload_cache.rs
// └── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
use super::*;

/// Render the inline todo-list card (`role == "todos"`). New payloads contain
/// both todo items and goal assessments; the legacy item-array shape remains
/// supported so older transcript entries keep rendering.
pub(crate) fn render_todos_message(
    msg: &DisplayMessage,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    // Historical transcript cards must not evict the pinned snapshot.
    let Some(payload) = TodoCardPayload::parse(&msg.content) else {
        return render_system_message(msg, width, diff_mode);
    };
    let body = render_todo_card(&payload, width.saturating_sub(4), true, None);
    let (done, total) = todo_counts(&payload.todos);
    let mut lines = render_rounded_box(
        &format!("Todos {done}/{total}"),
        body,
        usize::from(width),
        Style::default().fg(todo_border_color()),
    );
    if markdown::center_code_blocks() {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}

/// Dedicated composer chrome, one non-wrapping row per todo awaiting the
/// user's authorization and per goal declared impossible.
pub(in crate::tui::ui) fn todo_blocker_footer(
    payload: Option<&str>,
    width: u16,
) -> Vec<Line<'static>> {
    let Some(payload) = payload.and_then(cached_todo_payload) else {
        return Vec::new();
    };
    render_todo_blocker_footer(&payload, width)
}

/// Full blocker prose belongs below the response, outside the pinned chrome.
pub(in crate::tui::ui) fn todo_blocker_notes(payload: Option<&str>) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if let Some(payload) = payload
        && let Some(payload) = cached_todo_payload(payload)
    {
        for todo in payload
            .todos
            .iter()
            .filter(|todo| crate::todo::todo_requires_user_auth(todo))
        {
            if lines.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(
                format!(
                    "  ✋ {}: {}",
                    todo.content
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    todo_complete_blocker_detail(todo)
                ),
                Style::default().fg(todo_warning_color()),
            ));
        }
    }
    lines
}

/// Todo card for the pinned band at the top of the viewport. The band owns
/// its full rows (info widgets never dock beside it), so the card spans the
/// whole available width instead of the transcript's readability cap.
#[cfg(test)]
pub(crate) fn render_pinned_todos_message(
    msg: &DisplayMessage,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    let lines = match TodoCardPayload::parse(&msg.content) {
        Some(payload) => render_todo_card(&payload, width, false, None),
        None => render_system_message(msg, width, diff_mode),
    };
    pinned_card::fit_rows(lines, width)
}

/// Unboxed todo card rows at `width` columns. `cap_width` applies the
/// transcript's readability cap; `overflow_budget` puts active work first.
pub(super) fn render_todo_card(
    payload: &TodoCardPayload,
    width: u16,
    cap_width: bool,
    overflow_budget: Option<usize>,
) -> Vec<Line<'static>> {
    if width == 0 {
        return Vec::new();
    }
    let active_first = overflow_budget.is_some();
    let TodoCardPayload {
        todos,
        plan,
        goals,
        agents,
        background_tasks,
    } = payload;
    let mut agents = agents.clone();
    todo_stages::assign_gateway_icons(todos, &mut agents);
    if !cap_width {
        // Keep task status/progress while live agent activity moves below the composer.
        // Gateway lane status is shown on the pinned card itself (ruling, 2026-12-20).
        for agent in agents
            .iter_mut()
            .filter(|agent| !agent.session_id.starts_with("gateway-swarm:::"))
        {
            if agent.wait_reason.is_some()
                && jcode_tui_render::swarm_gallery::is_active_status(&agent.status)
            {
                agent.status = "waiting".into();
            }
            agent.live_status = None;
            if !matches!(
                agent.status.as_str(),
                "failed" | "crashed" | "stopped" | "cancelled"
            ) {
                agent.activity = None;
            }
            agent.age_secs = None;
            agent.activity_age_secs = None;
        }
    }

    let centered = false;
    let meta_style = Style::default().fg(todo_meta_color());
    let card_width = if cap_width {
        usize::from(width).clamp(1, 120)
    } else {
        usize::from(width).max(1)
    };
    let base_indent = "";
    let inner_width = card_width;
    // Long assessment prose is useful in a wide transcript, but wrapping it
    // with a hanging label quickly overwhelms the actual task list in a narrow
    // terminal. Keep those details to one ellipsized line at small widths.
    let compact_details = inner_width < 72;

    let mut lines = Vec::new();
    // Finished transcript cards are a compact historical marker. Keep the
    // saved payload intact and leave the pinned/live view detailed, but omit
    // item titles, descriptions and assessment prose from this view. Preserve
    // lane names so each compact dot strip still has meaningful context.
    if cap_width
        && !todos.is_empty()
        && todos
            .iter()
            .all(|todo| !crate::todo::is_incomplete_todo(todo))
    {
        lines = render_finished_todo_summary(todos, base_indent, inner_width, None);
        todo_summary::push_future_directions(
            &mut lines,
            &plan.future_work,
            base_indent,
            inner_width,
        );
        if centered {
            left_pad_lines_for_centered_mode(&mut lines, width);
        }
        // At widths below the normal card gutter, even the indent must fit.
        return lines
            .iter()
            .map(|line| super::truncate_line_with_ellipsis_to_width(line, width as usize))
            .collect();
    }
    push_todo_plan_details(
        &mut lines,
        plan,
        goals,
        base_indent,
        inner_width,
        compact_details,
    );
    if todos.is_empty() {
        lines.push(todo_card_line(
            vec![Span::styled(
                "No tasks yet. The model populates them as work is planned.",
                meta_style,
            )],
            base_indent,
            inner_width,
        ));
    } else {
        // Partition into first-seen-order groups (ungrouped bucket last). When
        // no todo declares a group, keep a flat list without headers.
        let group_of = |todo: &crate::todo::TodoItem| -> Option<String> {
            todo.group
                .as_deref()
                .map(str::trim)
                .filter(|g| !g.is_empty())
                .map(str::to_string)
        };
        let has_groups = todos.iter().any(|t| group_of(t).is_some());
        let mut all_refs: Vec<&crate::todo::TodoItem> = todos.iter().collect();
        // Compute the execution layout once. The header, phase pips, and
        // lane rows all refer to the same ordered task indices.
        let stages = todo_stages::ordered_layout(&all_refs);
        lines.push(render_todo_stage_status_header(
            &all_refs,
            &agents,
            &stages,
            base_indent,
            inner_width,
            cap_width,
        ));
        if !stages.is_empty() {
            // Stage grid: groups become lanes inside each stage, so they are
            // drawn as column headers instead of goal sections.
            let goal = todo_card_goal_for_group(goals, None);
            push_todo_goal_details(&mut lines, goal, base_indent, inner_width, compact_details);
            todo_stages::push_ordered_stage_lines(
                &mut lines,
                &all_refs,
                &agents,
                background_tasks,
                base_indent,
                inner_width,
                todo_stages::StageLayout {
                    stages: &stages,
                    overflow_budget,
                },
            );
        } else if has_groups {
            let mut groups: Vec<(Option<String>, Vec<&crate::todo::TodoItem>)> = Vec::new();
            for todo in todos {
                let key = group_of(todo);
                if let Some(entry) = groups.iter_mut().find(|(existing, _)| *existing == key) {
                    entry.1.push(todo);
                } else {
                    groups.push((key, vec![todo]));
                }
            }
            groups.sort_by_key(|(key, _)| key.is_none());
            if active_first {
                for (_, items) in &mut groups {
                    items.sort_by_key(|t| todo_stages::work_rank(&[t], &agents));
                }
                groups.sort_by_key(|(_, items)| todo_stages::work_rank(items, &agents));
            }
            for (group, items) in &groups {
                let label = group.as_deref().unwrap_or("other");
                let goal = todo_card_goal_for_group(goals, group.as_deref());
                lines.push(todo_stages::render_group_header(
                    label,
                    items,
                    &agents,
                    base_indent,
                    inner_width,
                ));
                if goals.len() > 1
                    && let Some(goal) = goal
                {
                    push_todo_outcome_states(
                        &mut lines,
                        std::slice::from_ref(goal),
                        base_indent,
                        inner_width,
                    );
                }
                push_todo_goal_details(&mut lines, goal, base_indent, inner_width, compact_details);
                push_todo_item_lines(
                    &mut lines,
                    items,
                    &agents,
                    background_tasks,
                    base_indent,
                    inner_width,
                );
            }
        } else {
            let goal = todo_card_goal_for_group(goals, None);
            if goal.is_some() {
                push_todo_goal_details(&mut lines, goal, base_indent, inner_width, compact_details);
            }
            if active_first {
                all_refs.sort_by_key(|t| todo_stages::work_rank(&[t], &agents));
            }
            push_todo_item_lines(
                &mut lines,
                &all_refs,
                &agents,
                background_tasks,
                base_indent,
                inner_width,
            );
        }
    }

    for todo in todos
        .iter()
        .filter(|todo| cap_width && crate::todo::todo_requires_user_auth(todo))
    {
        for chunk in wrap_todo_detail(
            &format!(
                "✋ {}: {}",
                todo.content,
                todo_complete_blocker_detail(todo)
            ),
            inner_width.max(1),
        ) {
            lines.push(todo_card_line(
                vec![Span::styled(
                    chunk,
                    Style::default().fg(todo_warning_color()),
                )],
                base_indent,
                inner_width,
            ));
        }
    }
    lines
}
