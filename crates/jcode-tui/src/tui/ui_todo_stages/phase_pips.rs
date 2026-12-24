// Purpose: Order the plan phases and draw one pip for each todo in the header row.
// Invariants: Compress pips in proportion to the phases if they do not fit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages/phase_pips.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages.rs
use super::*;

fn stage_color() -> Color {
    rgb(150, 130, 210)
}

/// Lay out todos with stage lanes ordered consistently: a group keeps the same
/// relative column order in every stage it appears in.
pub(in crate::tui::ui::messages) fn ordered_layout(
    todos: &[&crate::todo::TodoItem],
) -> Vec<crate::todo::stages::TodoStage> {
    if !crate::todo::stages::has_stages(todos.iter().copied()) {
        return Vec::new();
    }
    let mut stages = crate::todo::stages::stage_layout(todos);
    let mut order = std::collections::HashMap::new();
    for stage in &mut stages {
        for lane in &stage.lanes {
            if let Some(group) = &lane.group {
                let next = order.len();
                order.entry(group.clone()).or_insert(next);
            }
        }
        stage.lanes.sort_by_cached_key(|lane| {
            lane.group
                .as_ref()
                .and_then(|group| order.get(group).copied())
                .unwrap_or(usize::MAX)
        });
    }
    stages
}

/// Index of the first stage that still has open work.
pub(super) fn current_stage(
    stages: &[crate::todo::stages::TodoStage],
    todos: &[&crate::todo::TodoItem],
) -> Option<usize> {
    stages
        .iter()
        .position(|stage| stage.item_indices().any(|i| !is_done(todos[i])))
}

pub(super) fn todo_pip_status(todo: &crate::todo::TodoItem) -> &str {
    if crate::todo::todo_requires_user_auth(todo) {
        "requires_user_auth"
    } else if crate::todo::is_incomplete_todo(todo) && !todo.blocked_by.is_empty() {
        "blocked"
    } else if todo.status == "in_progress" && todo.assigned_to.as_deref() == Some("@self") {
        "self_in_progress"
    } else {
        &todo.status
    }
}

pub(super) fn pip_span(todo: &crate::todo::TodoItem) -> Span<'static> {
    status_pip_span(todo_pip_status(todo))
}

pub(super) fn status_pip_span(status: &str) -> Span<'static> {
    let (glyph, color) = match status {
        "requires_user_auth" => ("✋", rgb(225, 165, 90)),
        "blocked" => ("⊘", rgb(225, 165, 90)),
        "completed" => ("●", rgb(100, 180, 100)),
        "in_progress" => ("●", asap_color()),
        "self_in_progress" => ("●", rgb(255, 200, 100)),
        _ => ("○", rgb(90, 90, 105)),
    };
    Span::styled(glyph, Style::default().fg(color))
}

/// Header pips labelled per phase: `phase 1 ●●●  phase 2 ●○  phase 3 ○○`.
///
/// Narrower widths fall back to `1 ●●●  2 ●○`, then proportionally compressed
/// per-phase pips that preserve each phase's status ratio, and finally plain
/// proportional pips if even one pip per phase cannot fit. A list without
/// stages produces the same pips as before.
pub(crate) fn push_stage_pips(
    spans: &mut Vec<Span<'static>>,
    todos: &[&crate::todo::TodoItem],
    max_width: usize,
) {
    push_layout_pips(spans, todos, &ordered_layout(todos), max_width);
}

pub(in crate::tui::ui::messages) fn push_layout_pips(
    spans: &mut Vec<Span<'static>>,
    todos: &[&crate::todo::TodoItem],
    stages: &[crate::todo::stages::TodoStage],
    max_width: usize,
) {
    if stages.is_empty() {
        push_todo_status_pips(spans, todos.iter().copied(), max_width);
        return;
    }
    let current = current_stage(stages, todos);
    let label_style = |index: usize| phase_style(index, current);
    let exact_variant = |prefix: &str| -> Vec<Span<'static>> {
        let mut out = Vec::new();
        for (index, stage) in stages.iter().enumerate() {
            if index > 0 {
                out.push(Span::raw("  "));
            }
            let label = match stage.number {
                Some(n) => format!("{prefix}{n} "),
                None => String::new(),
            };
            if !label.is_empty() {
                out.push(Span::styled(label, label_style(index)));
            }
            out.extend(stage.item_indices().map(|i| pip_span(todos[i])));
        }
        out
    };
    // Each pip takes at least one cell. Huge plans always use compression.
    if todos.len() <= max_width {
        for prefix in ["phase ", ""] {
            let candidate = exact_variant(prefix);
            if width_of(&candidate) <= max_width {
                spans.extend(candidate);
                return;
            }
        }
    }

    // Proportionally compress pips per stage so each stage keeps its status
    // ratio in dots instead of collapsing to done/total numbers.
    let labels: Vec<String> = stages
        .iter()
        .map(|stage| match stage.number {
            Some(n) => format!("{n} "),
            None => String::new(),
        })
        .collect();
    let fixed_width: usize =
        labels.iter().map(|l| l.width()).sum::<usize>() + stages.len().saturating_sub(1) * 2;
    let pip_budget = max_width.saturating_sub(fixed_width);
    let non_empty = stages.iter().filter(|s| !s.is_empty()).count();
    if non_empty > 0 && pip_budget >= non_empty {
        let total_items: usize = stages.iter().map(|s| s.len()).sum();
        let target = pip_budget.min(total_items);
        let mut alloc: Vec<usize> = stages
            .iter()
            .map(|stage| {
                if stage.is_empty() {
                    0
                } else {
                    (((stage.len() as f64 / total_items as f64) * target as f64).round() as usize)
                        .clamp(1, stage.len())
                }
            })
            .collect();
        let mut sum: usize = alloc.iter().sum();
        while sum > target {
            if let Some((idx, _)) = alloc
                .iter()
                .enumerate()
                .filter(|(_, a)| **a > 1)
                .max_by_key(|(_, a)| **a)
            {
                alloc[idx] -= 1;
                sum -= 1;
            } else {
                break;
            }
        }
        while sum < target {
            if let Some((idx, _)) = stages
                .iter()
                .enumerate()
                .filter(|(i, s)| alloc[*i] < s.len())
                .max_by_key(|(i, s)| s.len() - alloc[*i])
            {
                alloc[idx] += 1;
                sum += 1;
            } else {
                break;
            }
        }
        let mut out = Vec::new();
        for (index, stage) in stages.iter().enumerate() {
            if index > 0 {
                out.push(Span::raw("  "));
            }
            if !labels[index].is_empty() {
                out.push(Span::styled(labels[index].clone(), label_style(index)));
            }
            push_todo_status_pips(
                &mut out,
                stage.item_indices().map(|i| todos[i]),
                alloc[index],
            );
        }
        if width_of(&out) <= max_width {
            spans.extend(out);
            return;
        }
    }

    push_todo_status_pips(spans, todos.iter().copied(), max_width);
}

/// Style for everything that belongs to one phase: its header label and the
/// names of its lanes share it, so a lane visibly belongs to its phase. The
/// active phase is bold, finished phases normal, later phases dimmed.
pub(super) fn phase_style(index: usize, current: Option<usize>) -> Style {
    match current {
        Some(current) if index == current => Style::default().fg(stage_color()).bold(),
        Some(current) if index > current => Style::default().fg(later_phase_color()),
        _ => Style::default().fg(stage_color()),
    }
}

pub(super) fn later_phase_color() -> Color {
    rgb(105, 100, 135)
}
