// Purpose: Render plan intent, goal scores and outcome states below a todo card header.
// Invariants: Hide passing gates and wrap details under their label.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_card_details.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// └── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
use super::*;

fn todo_goal_score_segments(goal: &crate::todo::TodoGoal) -> Vec<Vec<Span<'static>>> {
    let mut segments: Vec<Vec<Span<'static>>> = Vec::new();
    let mut states: Vec<(&str, String, Color)> = Vec::new();
    if !crate::todo::feedback_loop_passes(goal.closed_feedback_loop) {
        let (state, color) = goal.closed_feedback_loop.map_or_else(
            || ("missing".to_string(), todo_failure_color()),
            |state| {
                let color = if state <= crate::todo::FeedbackLoopState::Weak {
                    todo_failure_color()
                } else {
                    todo_warning_color()
                };
                (state.as_str().to_string(), color)
            },
        );
        states.push(("Closed feedback loop", state, color));
    }
    if !crate::todo::feedback_loop_relevance_passes(goal) {
        let (state, color) = goal.feedback_loop_relevance.map_or_else(
            || ("missing".to_string(), todo_failure_color()),
            |state| {
                let color = if state == crate::todo::FeedbackLoopRelevance::Indirect {
                    todo_failure_color()
                } else {
                    todo_warning_color()
                };
                (state.as_str().to_string(), color)
            },
        );
        states.push(("Relevance", state, color));
    }
    if !crate::todo::feedback_loop_coverage_passes(goal) {
        let (state, color) = goal.feedback_loop_coverage.map_or_else(
            || ("missing".to_string(), todo_failure_color()),
            |state| {
                let color = if state == crate::todo::FeedbackLoopCoverage::Narrow {
                    todo_failure_color()
                } else {
                    todo_warning_color()
                };
                (state.as_str().to_string(), color)
            },
        );
        states.push(("Coverage", state, color));
    }
    if !crate::todo::feedback_loop_traceability_passes(goal) {
        let (state, color) = goal.feedback_loop_traceability.map_or_else(
            || ("missing".to_string(), todo_failure_color()),
            |state| {
                let color = if state == crate::todo::FeedbackLoopTraceability::Unmapped {
                    todo_failure_color()
                } else {
                    todo_warning_color()
                };
                (state.as_str().to_string(), color)
            },
        );
        states.push(("Traceability", state, color));
    }

    if states.is_empty() {
        segments.push(vec![Span::styled(
            "✓ All quality gates passing",
            Style::default().fg(todo_score_color()),
        )]);
    }

    for (label, state, color) in states {
        segments.push(vec![
            Span::styled(
                format!("{} ", label),
                Style::default().fg(todo_label_color()),
            ),
            Span::styled(state, Style::default().fg(color)),
        ]);
    }

    segments
}

pub(super) fn wrap_todo_detail(value: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();

    for word in value.split_whitespace() {
        let word_width = word.width();
        if !current.is_empty() && current.width() + 1 + word_width <= width {
            current.push(' ');
            current.push_str(word);
            continue;
        }
        if current.is_empty() && word_width <= width {
            current.push_str(word);
            continue;
        }
        if !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
        }
        if word_width <= width {
            current.push_str(word);
            continue;
        }
        let mut word_chunks = split_by_display_width(word, width).into_iter().peekable();
        while let Some(chunk) = word_chunks.next() {
            if word_chunks.peek().is_some() {
                chunks.push(chunk);
            } else {
                current = chunk;
            }
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Plan-level assessment lines shown once above the todo groups.
pub(super) fn push_todo_plan_details(
    lines: &mut Vec<Line<'static>>,
    plan: &crate::todo::TodoPlan,
    goals: &[crate::todo::TodoGoal],
    base_indent: &str,
    inner_width: usize,
    compact_details: bool,
) {
    let intention = plan
        .user_intention
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    if let Some(state) = plan.understands_user_intent {
        let state_color = match state {
            crate::todo::IntentUnderstanding::Uncertain => todo_failure_color(),
            crate::todo::IntentUnderstanding::Partial => todo_warning_color(),
            crate::todo::IntentUnderstanding::Clear => todo_score_color(),
        };
        let mut spans = vec![
            Span::styled("Intent ", Style::default().fg(todo_label_color())),
            Span::styled(state.as_str().to_string(), Style::default().fg(state_color)),
            Span::styled(": ", Style::default().fg(todo_label_color())),
        ];
        if let Some(intention) = intention {
            spans.push(Span::styled(
                intention.to_string(),
                Style::default().fg(todo_meta_color()),
            ));
        }
        lines.push(todo_card_line(spans, base_indent, inner_width));
    } else if let Some(intention) = intention {
        push_todo_detail(
            lines,
            "Intent",
            intention,
            base_indent,
            inner_width,
            compact_details,
        );
    }
    push_todo_outcome_states(lines, goals, base_indent, inner_width);
}

pub(super) fn push_todo_outcome_states(
    lines: &mut Vec<Line<'static>>,
    goals: &[crate::todo::TodoGoal],
    base_indent: &str,
    inner_width: usize,
) {
    if let Some(state) = goals.iter().filter_map(|goal| goal.delivery_state).min() {
        let state_color = delivery_color(state);
        lines.push(todo_card_line(
            vec![
                Span::styled("Delivery ", Style::default().fg(todo_label_color())),
                Span::styled(state.as_str().to_string(), Style::default().fg(state_color)),
            ],
            base_indent,
            inner_width,
        ));
    }
}

fn push_todo_detail(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    base_indent: &str,
    inner_width: usize,
    compact: bool,
) {
    if !compact {
        push_todo_wrapped_detail(lines, label, value, base_indent, inner_width);
        return;
    }

    let prefix = format!("  {} · ", label);
    lines.push(todo_card_line(
        vec![
            Span::styled(prefix, Style::default().fg(todo_label_color())),
            Span::styled(value.to_string(), Style::default().fg(todo_meta_color())),
        ],
        base_indent,
        inner_width,
    ));
}

/// Wrap one labeled detail line to the card width.
fn push_todo_wrapped_detail(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    base_indent: &str,
    inner_width: usize,
) {
    let prefix = format!("  {} · ", label);
    let prefix_width = prefix.width();
    let available = inner_width.saturating_sub(prefix_width).max(1);
    for (index, chunk) in wrap_todo_detail(value, available).into_iter().enumerate() {
        lines.push(todo_card_line(
            vec![
                Span::styled(
                    if index == 0 {
                        prefix.clone()
                    } else {
                        " ".repeat(prefix_width)
                    },
                    Style::default().fg(todo_label_color()),
                ),
                Span::styled(chunk, Style::default().fg(todo_meta_color())),
            ],
            base_indent,
            inner_width,
        ));
    }
}

pub(super) fn push_todo_goal_details(
    lines: &mut Vec<Line<'static>>,
    goal: Option<&crate::todo::TodoGoal>,
    base_indent: &str,
    inner_width: usize,
    _compact_details: bool,
) {
    let Some(goal) = goal else {
        return;
    };
    // Pack gate segments onto as few rows as fit, separated by " · ", and
    // only wrap to a new row when the next segment would overflow.
    let available = inner_width.saturating_sub(2).max(1);
    let separator_width = " · ".width();
    let mut row: Vec<Span<'static>> = Vec::new();
    let mut row_width = 0usize;
    for segment in todo_goal_score_segments(goal) {
        let segment_width = Line::from(segment.clone()).width();
        if !row.is_empty() && row_width + separator_width + segment_width > available {
            let mut spans = vec![Span::raw("  ")];
            spans.append(&mut row);
            lines.push(todo_card_line(spans, base_indent, inner_width));
            row_width = 0;
        }
        if !row.is_empty() {
            row.push(Span::styled(" · ", Style::default().fg(dim_color())));
            row_width += separator_width;
        }
        row_width += segment_width;
        row.extend(segment);
    }
    if !row.is_empty() {
        let mut spans = vec![Span::raw("  ")];
        spans.extend(row);
        lines.push(todo_card_line(spans, base_indent, inner_width));
    }
}
