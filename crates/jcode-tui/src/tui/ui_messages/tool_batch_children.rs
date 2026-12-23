// Purpose: Render the calls of a batch with their failures and nested cards.
// Invariants: Every call keeps its own row and a failed call shows a reason.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tool_batch_children.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_messages/gmail_drafts.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_assessment_updates.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui_tools/batch.rs
// └── crates/jcode-tui/src/tui/ui_tools/previews.rs
use super::*;

pub(super) fn push_batch_children(
    lines: &mut Vec<Line<'static>>,
    status: &tools_ui::ToolStatus<'_>,
    row_width: usize,
) {
    let batch_counts = status.counts;
    let all_failed = batch_counts.is_some_and(|counts| {
        counts.failed > 0 && counts.succeeded == 0 && counts.total() == status.children.len()
    });
    for child in &status.children {
        let params = tools_ui::batch_subcall_params(child.input);
        let intent = tools_ui::batch_subcall_intent(child.input, &params);

        let sub_tc = ToolCall {
            id: String::new(),
            name: tools_ui::resolve_display_tool_name(child.name).to_string(),
            input: params,
            intent,
            thought_signature: None,
        };

        let sub_result = child.output;
        let failure = child.failure.as_deref();
        let sub_errored = failure.is_some() || all_failed;
        let (sub_icon, sub_icon_color) = if sub_errored {
            ("✗", rgb(220, 100, 100))
        } else if child.missing_status() {
            ("?", dim_color())
        } else {
            ("✓", rgb(100, 180, 100))
        };

        lines.push(tools_ui::render_batch_subcall_line(
            &sub_tc,
            sub_icon,
            sub_icon_color,
            50,
            Some(row_width),
            sub_result,
        ));

        if sub_errored {
            lines.push(compact_failure_line(
                failure.unwrap_or("Batch did not return a diagnostic for this call"),
                row_width,
                4,
            ));
            continue;
        }

        if let Some(result) = sub_result
            && let Some(mut draft_lines) =
                render_gmail_draft_card(&sub_tc, result, sub_errored, row_width.saturating_sub(4))
        {
            for line in &mut draft_lines {
                line.spans.insert(0, Span::raw("    "));
            }
            lines.extend(draft_lines);
        }

        if tools_ui::canonical_tool_name(&sub_tc.name) == "todo"
            && !sub_errored
            && let Some(result) = sub_result
            && let Some(parsed) = parse_todo_tool_output(result)
        {
            let nested_width = row_width.saturating_sub(4).max(1).min(u16::MAX as usize) as u16;
            let mut todo_lines = if parsed.goal_updates.is_empty() && parsed.plan_update.is_none() {
                let payload = serde_json::json!({
                    "todos": parsed.todos,
                    "plan": parsed.plan,
                    "goals": parsed.goals,
                })
                .to_string();
                render_todos_message(
                    &DisplayMessage::todos(payload),
                    nested_width,
                    crate::config::DiffDisplayMode::Off,
                )
            } else {
                render_todo_assessment_updates(
                    parsed.plan_update.as_ref(),
                    &parsed.goal_updates,
                    nested_width,
                )
            };
            for line in &mut todo_lines {
                line.spans.insert(0, Span::raw("    "));
            }
            lines.extend(todo_lines);
        }
    }
}
