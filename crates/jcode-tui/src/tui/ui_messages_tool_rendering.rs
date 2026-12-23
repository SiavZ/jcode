// Purpose: Render a tool call as its row, failure reason, preview and nested output.
// Invariants: Show a failed call with its reason even if its tool metadata is lost.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// ├── crates/jcode-tui/src/tui/ui_messages/gmail_drafts.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/plain_output.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_assessment_updates.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_batch_children.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// ├── crates/jcode-tui/src/tui/ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// └── crates/jcode-tui/src/tui/ui_tools/batch.rs
//! Tool message rendering.

use super::*;

#[path = "ui_messages/tool_batch_children.rs"]
mod tool_batch_children;
#[path = "ui_messages/tool_inline_diff.rs"]
mod tool_inline_diff;
#[path = "ui_messages/tool_memory_cards.rs"]
mod tool_memory_cards;
use tool_batch_children::push_batch_children;
use tool_inline_diff::push_inline_diff;
use tool_memory_cards::{render_memory_recall_card, render_memory_store_card};

#[cfg(test)]
pub(crate) fn render_tool_message(
    msg: &DisplayMessage,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
) -> Vec<Line<'static>> {
    render_tool_message_with_status(
        msg,
        width,
        diff_mode,
        &tools_ui::ToolStatus::new(msg.tool_data.as_ref(), &msg.content),
    )
}

pub(crate) fn render_tool_message_with_status(
    msg: &DisplayMessage,
    width: u16,
    diff_mode: crate::config::DiffDisplayMode,
    status: &tools_ui::ToolStatus<'_>,
) -> Vec<Line<'static>> {
    let output_failed = status.failed();
    if !output_failed && let Some(lines) = render_scheduled_tool_message(msg, width) {
        return lines;
    }

    let centered = markdown::center_code_blocks();

    // A restored or remotely mirrored transcript can occasionally retain the
    // todo result while losing its paired ToolCall metadata. Recognize the
    // structured todo payload itself so the full card never disappears merely
    // because that display-only association was unavailable.
    let is_todo_tool = msg
        .tool_data
        .as_ref()
        .is_none_or(|tc| tools_ui::canonical_tool_name(&tc.name) == "todo");
    if is_todo_tool
        && !output_failed
        && let Some(parsed) = parse_todo_tool_output(&msg.content)
    {
        if !parsed.goal_updates.is_empty() || parsed.plan_update.is_some() {
            return render_todo_assessment_updates(
                parsed.plan_update.as_ref(),
                &parsed.goal_updates,
                width,
            );
        }
        // An empty todo read (the model probing the list before planning) has
        // nothing to show. Rendering the "No tasks yet" placeholder card there
        // just adds transcript noise, so collapse it to a compact line.
        if parsed.todos.is_empty() && parsed.goals.is_empty() {
            return vec![Line::from(vec![
                Span::raw("  "),
                Span::styled("todo", Style::default().fg(todo_meta_color())),
                Span::styled("  no tasks", Style::default().fg(dim_color())),
            ])];
        }
        let payload = serde_json::json!({
            "todos": parsed.todos,
            "plan": parsed.plan,
            "goals": parsed.goals,
        })
        .to_string();
        return render_todos_message(
            &DisplayMessage::todos(payload),
            width,
            crate::config::DiffDisplayMode::Off,
        );
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    // A restored error is still actionable even if its ToolCall was lost.
    // Give it a real row (and copy target) without inventing any arguments.
    let fallback;
    let tc = match &msg.tool_data {
        Some(tc) => tc,
        None if output_failed || status.counts.is_some() => {
            fallback = ToolCall {
                name: "tool".into(),
                ..Default::default()
            };
            &fallback
        }
        None => return lines,
    };

    let token_badge = tool_output_token_badge(&msg.content);
    let usage_label =
        || tools_ui::tool_usage_label(&token_badge.label, msg.duration_secs, &msg.content);

    if tools_ui::is_memory_store_tool(tc) && !output_failed {
        return render_memory_store_card(tc, width, centered, usage_label);
    }

    if tools_ui::is_memory_recall_tool(tc)
        && !output_failed
        && let Some(card) = render_memory_recall_card(msg, width, centered, usage_label)
    {
        return card;
    }

    let batch_counts = status.counts;
    let is_partial_batch = output_failed && batch_counts.is_some_and(|counts| counts.succeeded > 0);
    let is_error = output_failed && !is_partial_batch;

    let (icon, icon_color) = if is_partial_batch {
        ("⚠", rgb(214, 184, 92))
    } else if is_error {
        ("✗", rgb(220, 100, 100))
    } else if status.children.iter().any(|child| child.missing_status()) {
        ("?", dim_color())
    } else {
        ("✓", rgb(100, 180, 100))
    };

    let is_edit_tool = tools_ui::is_edit_tool_name(&tc.name);
    let (additions, deletions) = if is_edit_tool {
        diff_change_counts_for_tool(tc, &msg.content)
    } else {
        (0, 0)
    };
    let has_diff_changes = additions > 0 || deletions > 0;
    let has_inline_diff = is_edit_tool
        && diff_mode.is_inline()
        && (has_diff_changes || !is_error)
        && edit_tool_has_inline_diff(tc, &msg.content);
    let show_header_diff_counts = has_diff_changes && !has_inline_diff;

    let block_width = if centered {
        super::super::centered_content_block_width(width, 96)
    } else {
        width as usize
    };
    let row_width = block_width.saturating_sub(1);
    let token_suffix = tools_ui::tool_usage_suffix(
        token_badge.label,
        token_badge.color,
        msg.duration_secs,
        &msg.content,
    );
    let display_name = if batch_counts.is_some() {
        "batch".to_string()
    } else {
        tools_ui::resolve_display_tool_name(&tc.name).to_string()
    };
    let intent = tc
        .intent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // The default compact row shows just the intent. Do not measure and
    // format a command, path or arguments only to discard them. The inline
    // diff also carries the path unless the edit failed.
    let show_summary = (intent.is_none() || is_partial_batch || tools_ui::show_tool_call_details())
        && (!has_inline_diff || is_error);
    let summary = if !show_summary {
        String::new()
    } else if let Some(counts) = batch_counts {
        if counts.failed > 0 {
            if counts.succeeded == 0 {
                format!("{}/{} failed", counts.failed, counts.total())
            } else {
                format!("{}/{} succeeded", counts.succeeded, counts.total())
            }
        } else if counts.total() == 1 {
            "1 call".to_string()
        } else {
            format!("{} calls", counts.total())
        }
    } else {
        let base_prefix = format!("  {} {} ", icon, display_name);
        let edit_suffix_width = if show_header_diff_counts {
            UnicodeWidthStr::width(format!(" (+{} -{})", additions, deletions).as_str())
        } else {
            0
        };
        let reserved_summary_width = row_width
            .saturating_sub(UnicodeWidthStr::width(base_prefix.as_str()))
            .saturating_sub(token_suffix.width())
            .saturating_sub(edit_suffix_width);
        let intent_reserved_width = intent
            .map(|intent| UnicodeWidthStr::width(intent).saturating_add(3))
            .unwrap_or(0)
            .min(reserved_summary_width.saturating_sub(8));
        let technical_summary_width = reserved_summary_width.saturating_sub(intent_reserved_width);

        if tc.name == "subagent"
            && let Some(title) = msg
                .title
                .as_deref()
                .filter(|title| !title.trim().is_empty())
        {
            super::super::line_plain_text(&super::super::truncate_line_with_ellipsis_to_width(
                &Line::from(title.to_string()),
                technical_summary_width,
            ))
        } else {
            tools_ui::get_tool_summary_with_budget(tc, 50, Some(technical_summary_width))
        }
    };

    let mut tool_line = vec![
        Span::styled(format!("  {} ", icon), Style::default().fg(icon_color)),
        Span::styled(display_name, Style::default().fg(tool_color())),
    ];
    if let Some(intent) = intent {
        tool_line.push(Span::styled(" · ", Style::default().fg(dim_color())));
        tool_line.push(Span::styled(
            intent.to_string(),
            Style::default().fg(tool_color()),
        ));
        if !summary.is_empty() && summary != intent {
            tool_line.push(Span::styled(" · ", Style::default().fg(dim_color())));
            tool_line.push(Span::styled(summary, Style::default().fg(dim_color())));
        }
    } else if !summary.is_empty() {
        tool_line.push(Span::styled(
            format!(" {}", summary),
            Style::default().fg(dim_color()),
        ));
    }
    if show_header_diff_counts {
        tool_line.push(Span::styled(" (", Style::default().fg(dim_color())));
        tool_line.push(Span::styled(
            format!("+{}", additions),
            Style::default().fg(diff_add_color()),
        ));
        tool_line.push(Span::styled(" ", Style::default().fg(dim_color())));
        tool_line.push(Span::styled(
            format!("-{}", deletions),
            Style::default().fg(diff_del_color()),
        ));
        tool_line.push(Span::styled(")", Style::default().fg(dim_color())));
    }
    let rendered_tool_line =
        tools_ui::tool_header(&Line::from(tool_line), &token_suffix, row_width);
    lines.push(rendered_tool_line);
    // This is the requested speech, not confirmation that the player ran.
    if tools_ui::canonical_tool_name(&tc.name) == "speak"
        && let Some(text) = tc.input.get("text").and_then(|v| v.as_str())
        && row_width > 2
    {
        let plain = crate::message::strip_ansi_escape_sequences(text);
        for paragraph in plain.lines() {
            let clean: String = paragraph.chars().filter(|c| !c.is_control() && !matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
            for mut row in markdown::wrap_line(Line::from(clean), row_width as usize - 2) {
                row.spans
                    .insert(0, Span::styled("│ ", Style::default().fg(dim_color())));
                lines.push(row);
            }
        }
    }
    if let Some(reason) = status.failure.as_deref() {
        lines.push(compact_failure_line(reason, row_width, 2));
        // A partial batch has both an outer warning and usable child receipts.
        if status.children.is_empty() {
            if centered {
                super::super::left_pad_lines_to_block_width(&mut lines, width, block_width);
            }
            return lines;
        }
    }
    if let Some(draft_lines) = render_gmail_draft_card(tc, &msg.content, is_error, row_width) {
        lines.extend(draft_lines);
    }

    // Optionally render the full agentgrep search output inline in the
    // transcript. Gated behind `display.show_agentgrep_output` (default false)
    // so most users keep the compact one-line summary.
    if tools_ui::canonical_tool_name(&tc.name) == "agentgrep"
        && crate::config::config().display.show_agentgrep_output
        && !msg.content.trim().is_empty()
    {
        for line in render_agentgrep_output_body(&msg.content, row_width) {
            lines.push(line);
        }
    }

    // Fallback command preview on a second line only when the row has no
    // intent. With an intent present, the command summary is inline-only: it
    // shows on the tool row when it fits and is dropped otherwise, never
    // spilling onto a second line.
    if tools_ui::canonical_tool_name(&tc.name) == "bash"
        && intent.is_none()
        && !lines[0].spans.iter().any(|span| span.content.contains('$'))
        && let Some(command) = tc.input.get("command").and_then(|v| v.as_str())
    {
        let detail_width = row_width.saturating_sub(4).max(1);
        let command_detail = tools_ui::get_tool_summary_with_budget(tc, 80, Some(detail_width));
        if !command_detail.trim().is_empty() {
            let detail_line = Line::from(vec![
                Span::raw("    "),
                Span::styled(command_detail, Style::default().fg(dim_color())),
            ]);
            lines.push(super::super::truncate_line_with_ellipsis_to_width(
                &detail_line,
                row_width,
            ));
        } else if !command.trim().is_empty() {
            let fallback = format!("$ {}", command.trim());
            let detail_line = Line::from(vec![
                Span::raw("    "),
                Span::styled(fallback, Style::default().fg(dim_color())),
            ]);
            lines.push(super::super::truncate_line_with_ellipsis_to_width(
                &detail_line,
                row_width,
            ));
        }
    }

    if tools_ui::canonical_tool_name(&tc.name) == "bash"
        && tools_ui::show_bash_output()
        && msg.content.trim() != "Command completed successfully (no output)"
    {
        const MAX_COLLAPSED_OUTPUT_LINES: usize = 3;
        let output_lines = msg.content.lines().filter(|line| !line.trim().is_empty());
        let total = output_lines.clone().count();
        for output in output_lines.skip(total.saturating_sub(MAX_COLLAPSED_OUTPUT_LINES)) {
            let output_line = Line::from(vec![
                Span::raw("      "),
                Span::styled(output.to_string(), Style::default().fg(dim_color())),
            ]);
            lines.push(super::super::truncate_line_with_ellipsis_to_width(
                &output_line,
                row_width,
            ));
        }
    }

    if !status.children.is_empty() {
        push_batch_children(&mut lines, status, row_width);
    }

    if diff_mode.is_inline()
        && is_edit_tool
        && let Some(change_lines) = edit_tool_inline_diff_lines(tc, &msg.content)
    {
        push_inline_diff(
            &mut lines,
            tc,
            &change_lines,
            diff_mode.is_full_inline(),
            row_width,
            width,
        );
    }

    if centered {
        super::super::left_pad_lines_to_block_width(&mut lines, width, block_width);
    }

    lines
}
