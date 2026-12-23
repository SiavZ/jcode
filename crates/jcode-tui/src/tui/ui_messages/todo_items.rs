// Purpose: Render one todo row with its confidence, blockers and dependency progress.
// Invariants: A row never wraps and never invents progress for an indeterminate task.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// └── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
use super::*;

fn todo_card_confidence_label(todo: &crate::todo::TodoItem) -> Option<String> {
    if todo.status == "completed"
        && let (Some(planning), Some(completed)) = (todo.confidence, todo.completion_confidence)
        && planning != completed
    {
        return Some(format!("{}→{}", planning.as_str(), completed.as_str()));
    }
    let state = if todo.status == "completed" {
        todo.completion_confidence.or(todo.confidence)
    } else {
        todo.confidence
    };
    state.map(|state| state.as_str().to_string())
}

pub(super) fn render_todo_card_item_line(
    todo: &crate::todo::TodoItem,
    base_indent: &str,
    inner_width: usize,
) -> Line<'static> {
    todo_card_line(todo_card_item_spans(todo, false), base_indent, inner_width)
}

pub(super) fn todo_running_dependencies<'a>(
    todo: &crate::todo::TodoItem,
    tasks: &'a [TodoCardBackgroundTask],
) -> Vec<&'a TodoCardBackgroundTask> {
    if !crate::todo::is_incomplete_todo(todo) {
        return Vec::new();
    }
    tasks
        .iter()
        .filter(|task| todo.waiting_on.contains(&task.task_id))
        .collect()
}

/// Reuse the info widget's bar cells, colors and used/remaining convention.
/// Labels and separators are fitted separately so Unicode task names cannot
/// wrap, even though the shared renderer's fixed label is ASCII-oriented.
pub(super) fn todo_dependency_progress(
    tasks: &[&TodoCardBackgroundTask],
    width: usize,
) -> Line<'static> {
    if width < 10 {
        return Line::default();
    }
    let mut spans = Vec::new();
    let mut shown = 0;
    for task in tasks {
        let used: usize = spans
            .iter()
            .map(|span: &Span<'_>| span.content.width())
            .sum();
        let remaining = width.saturating_sub(used + if shown > 0 { 2 } else { 0 });
        if remaining < 10 {
            break;
        }
        let budget = remaining / (tasks.len() - shown).max(1);
        if shown > 0 {
            spans.push(Span::raw("  "));
        }
        let label_budget = budget.saturating_sub(15);
        let clean_label = task.label.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = super::truncate_line_with_ellipsis_to_width(
            &Line::from(Span::styled(
                clean_label,
                Style::default().fg(todo_meta_color()),
            )),
            label_budget,
        );
        let label_width = label.width();
        if label_width > 0 {
            spans.extend(label.spans);
            spans.push(Span::raw(" "));
        }
        let bar_budget = budget.saturating_sub(label_width + usize::from(label_width > 0));
        if let Some(percent) = task.percent.filter(|percent| percent.is_finite()) {
            let used = percent.clamp(0.0, 100.0).round() as u8;
            let bar = crate::tui::info_widget::render_usage_limit_bar(
                "",
                used,
                100 - used,
                None,
                (bar_budget + 7).min(u16::MAX as usize) as u16,
                crate::config::config().display.usage_display_used(),
            );
            spans.extend(bar.spans.into_iter().skip(1));
        } else {
            spans.push(Span::styled(
                "running",
                Style::default().fg(todo_meta_color()),
            ));
        }
        shown += 1;
    }
    if shown < tasks.len() {
        let suffix = format!(" +{}", tasks.len() - shown);
        let room = width.saturating_sub(suffix.width());
        spans = super::truncate_line_with_ellipsis_to_width(&Line::from(spans), room).spans;
        spans.push(Span::styled(suffix, Style::default().fg(todo_meta_color())));
    }
    super::truncate_line_with_ellipsis_to_width(&Line::from(spans), width)
}

/// Spans for one todo row: two-cell gutter, status glyph, content, and
/// (optionally) the confidence suffix. Callers own indent and truncation.
pub(super) fn todo_card_item_spans(
    todo: &crate::todo::TodoItem,
    with_confidence: bool,
) -> Vec<Span<'static>> {
    let blocked = crate::todo::is_incomplete_todo(todo) && !todo.blocked_by.is_empty();
    let is_completely_blocked = crate::todo::todo_requires_user_auth(todo);
    let (glyph, glyph_color) = if is_completely_blocked {
        ("✋", rgb(225, 165, 90))
    } else if blocked {
        ("⊘", rgb(225, 165, 90))
    } else {
        match todo.status.as_str() {
            "completed" => ("✓", rgb(105, 190, 125)),
            "in_progress" if todo.assigned_to.as_deref() == Some("@self") => {
                ("●", rgb(255, 200, 100))
            }
            "in_progress" => ("●", asap_color()),
            "cancelled" => ("✗", rgb(190, 105, 115)),
            _ => ("○", rgb(135, 145, 160)),
        }
    };
    let text_color = match todo.status.as_str() {
        "completed" => rgb(135, 150, 145),
        "cancelled" => rgb(145, 130, 135),
        "in_progress" => rgb(170, 190, 220),
        _ => rgb(155, 170, 195),
    };
    let mut spans = vec![
        Span::raw("  "),
        Span::styled(format!("{} ", glyph), Style::default().fg(glyph_color)),
        Span::styled(todo.content.clone(), Style::default().fg(text_color)),
    ];
    if crate::todo::is_incomplete_todo(todo)
        && !todo.waiting_on.is_empty()
        && let Some(reason) = todo
            .waiting_reason
            .as_deref()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
    {
        spans.push(Span::styled(
            format!(" · waiting: {reason}"),
            Style::default().fg(todo_warning_color()),
        ));
    }
    if with_confidence && let Some(label) = todo_card_confidence_label(todo) {
        spans.push(Span::styled(
            format!(" · {}", label),
            Style::default().fg(todo_confidence_color()),
        ));
    }
    spans
}

/// Single-line chrome is normalized before width fitting. Full reasons are
/// rendered as wrapped detail text in the card, not squeezed into its gutter.
pub(in crate::tui::ui) fn todo_complete_blocker_detail(todo: &crate::todo::TodoItem) -> String {
    todo.requires_user_auth
        .as_ref()
        .map(|blocker| {
            format!("Needs your login: {}", blocker.reason)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}
