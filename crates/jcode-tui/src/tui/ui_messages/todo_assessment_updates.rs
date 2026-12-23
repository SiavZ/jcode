// Purpose: Render plan and goal changes returned by the todo tool.
// Invariants: Show only changed fields and bound long narrative evidence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_assessment_updates.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_details.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// └── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
use super::*;

/// Concise refinement card for assessment-only todo writes: the plan-level
/// intent change first, then any per-goal quality updates.
pub(super) fn render_todo_assessment_updates(
    plan_update: Option<&crate::todo::TodoPlanChange>,
    goal_updates: &[crate::todo::TodoGoalChange],
    width: u16,
) -> Vec<Line<'static>> {
    let mut lines = render_todo_plan_update(plan_update, width);
    lines.extend(render_todo_goal_updates(goal_updates, width));
    lines
}

fn render_todo_plan_update(
    plan_update: Option<&crate::todo::TodoPlanChange>,
    width: u16,
) -> Vec<Line<'static>> {
    let Some(update) = plan_update else {
        return Vec::new();
    };
    let intent_is_unclear = !crate::todo::intent_understanding_passes(
        update
            .after
            .as_ref()
            .and_then(|plan| plan.understands_user_intent),
    );
    if !update
        .fields
        .contains(&crate::todo::TodoPlanField::UnderstandsUserIntent)
        && !(intent_is_unclear
            && update
                .fields
                .contains(&crate::todo::TodoPlanField::UserIntention))
    {
        return Vec::new();
    }
    let centered = markdown::center_code_blocks();
    let card_width = if centered {
        (width.saturating_sub(4) as usize).min(120)
    } else {
        (width.saturating_sub(2) as usize).min(100)
    }
    .max(1);
    let base_indent = if centered { "" } else { "  " };
    let inner_width = card_width.saturating_sub(base_indent.width()).max(1);
    let mut lines = vec![todo_card_line(
        vec![
            Span::styled("Plan", Style::default().fg(todo_group_color()).bold()),
            Span::styled("  updated", Style::default().fg(todo_meta_color())),
        ],
        base_indent,
        inner_width,
    )];

    for field in &update.fields {
        match field {
            crate::todo::TodoPlanField::UnderstandsUserIntent => push_todo_score_update(
                &mut lines,
                "Understands user intent",
                update
                    .before
                    .as_ref()
                    .and_then(|plan| plan.understands_user_intent)
                    .map(|state| state.as_str().to_string()),
                update
                    .after
                    .as_ref()
                    .and_then(|plan| plan.understands_user_intent)
                    .map(|state| state.as_str().to_string()),
                base_indent,
                inner_width,
            ),
            crate::todo::TodoPlanField::UserIntention if intent_is_unclear => {
                push_todo_text_update(
                    &mut lines,
                    "User intention",
                    update
                        .after
                        .as_ref()
                        .and_then(|plan| plan.user_intention.as_deref()),
                    base_indent,
                    inner_width,
                )
            }
            crate::todo::TodoPlanField::UserIntention | crate::todo::TodoPlanField::Title => {}
        }
    }

    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}

pub(super) fn render_todo_goal_updates(
    updates: &[crate::todo::TodoGoalChange],
    width: u16,
) -> Vec<Line<'static>> {
    let centered = markdown::center_code_blocks();
    let card_width = if centered {
        (width.saturating_sub(4) as usize).min(120)
    } else {
        (width.saturating_sub(2) as usize).min(100)
    }
    .max(1);
    let base_indent = if centered { "" } else { "  " };
    let inner_width = card_width.saturating_sub(base_indent.width()).max(1);
    let mut lines = Vec::new();

    for update in updates {
        // Narrative assessment fields remain available in the dedicated todos
        // view. Inline tool cards only show the compact state transitions so a
        // long feedback loop or stopping rationale cannot dominate the chat.
        let visible_fields = update.fields.iter().filter(|field| {
            !matches!(
                field,
                crate::todo::TodoGoalField::FeedbackLoop
                    | crate::todo::TodoGoalField::StoppingEvidence
            )
        });
        if visible_fields.clone().next().is_none() {
            continue;
        }
        let goal = update.after.as_ref().or(update.before.as_ref());
        let label = goal
            .and_then(|goal| goal.group.as_deref())
            .map(str::trim)
            .filter(|group| !group.is_empty())
            .unwrap_or("Goal");
        lines.push(todo_card_line(
            vec![
                Span::styled(
                    label.to_string(),
                    Style::default().fg(todo_group_color()).bold(),
                ),
                Span::styled("  updated", Style::default().fg(todo_meta_color())),
            ],
            base_indent,
            inner_width,
        ));

        for field in visible_fields {
            match field {
                crate::todo::TodoGoalField::ClosedFeedbackLoop => push_todo_score_update(
                    &mut lines,
                    "Closed feedback loop",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.closed_feedback_loop)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.closed_feedback_loop)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::FeedbackLoopRelevance => push_todo_score_update(
                    &mut lines,
                    "Feedback-loop relevance",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_relevance)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_relevance)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::FeedbackLoopCoverage => push_todo_score_update(
                    &mut lines,
                    "Feedback-loop coverage",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_coverage)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_coverage)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::FeedbackLoopTraceability => push_todo_score_update(
                    &mut lines,
                    "Feedback-loop traceability",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_traceability)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.feedback_loop_traceability)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::DeliveryState => push_colored_todo_score_update(
                    &mut lines,
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.delivery_state)
                        .map(delivery_color)
                        .unwrap_or_else(todo_meta_color),
                    "Delivery",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.delivery_state)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.delivery_state)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::VerificationState => continue,
                crate::todo::TodoGoalField::Autonomy => push_todo_score_update(
                    &mut lines,
                    "Autonomy",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.autonomy)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.autonomy)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::IterationMaturity => push_todo_score_update(
                    &mut lines,
                    "Iteration",
                    update
                        .before
                        .as_ref()
                        .and_then(|goal| goal.iteration_maturity)
                        .map(|state| state.as_str().to_string()),
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.iteration_maturity)
                        .map(|state| state.as_str().to_string()),
                    base_indent,
                    inner_width,
                ),
                crate::todo::TodoGoalField::FeedbackLoop
                | crate::todo::TodoGoalField::StoppingEvidence => unreachable!(),
                crate::todo::TodoGoalField::CannotComplete => push_todo_text_update(
                    &mut lines,
                    "Cannot complete",
                    update
                        .after
                        .as_ref()
                        .and_then(|goal| goal.cannot_complete.as_deref()),
                    base_indent,
                    inner_width,
                ),
            }
        }
    }

    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}

fn push_todo_score_update(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    before: Option<String>,
    after: Option<String>,
    base_indent: &str,
    inner_width: usize,
) {
    push_colored_todo_score_update(
        lines,
        todo_score_color(),
        label,
        before,
        after,
        base_indent,
        inner_width,
    );
}

fn push_colored_todo_score_update(
    lines: &mut Vec<Line<'static>>,
    after_color: Color,
    label: &str,
    before: Option<String>,
    after: Option<String>,
    base_indent: &str,
    inner_width: usize,
) {
    let mut spans = vec![
        Span::raw("  "),
        Span::styled(
            format!("{} ", label),
            Style::default().fg(todo_label_color()),
        ),
    ];
    match (before, after) {
        (Some(before), Some(after)) => {
            spans.push(Span::styled(before, Style::default().fg(todo_meta_color())));
            spans.push(Span::styled(" → ", Style::default().fg(todo_label_color())));
            spans.push(Span::styled(after, Style::default().fg(after_color)));
        }
        (None, Some(after)) => spans.push(Span::styled(after, Style::default().fg(after_color))),
        (_, None) => spans.push(Span::styled(
            "cleared",
            Style::default().fg(todo_meta_color()),
        )),
    }
    lines.push(todo_card_line(spans, base_indent, inner_width));
}

fn push_todo_text_update(
    lines: &mut Vec<Line<'static>>,
    label: &str,
    after: Option<&str>,
    base_indent: &str,
    inner_width: usize,
) {
    let value = after.map(str::trim).filter(|value| !value.is_empty());
    let prefix = format!("  {} · ", label);
    let prefix_width = prefix.width();
    let available = inner_width.saturating_sub(prefix_width).max(1);
    let chunks = value
        .map(|value| wrap_todo_detail(value, available))
        .filter(|chunks| !chunks.is_empty())
        .unwrap_or_else(|| vec!["cleared".to_string()]);
    for (index, chunk) in chunks.into_iter().enumerate() {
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
