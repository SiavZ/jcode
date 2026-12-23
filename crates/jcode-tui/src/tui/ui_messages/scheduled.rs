// Purpose: Parse and render scheduled session messages and schedule tool results.
// Invariants: Return nothing if the text is not a scheduled task, so other renderers can handle it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/memory_tiles.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// └── crates/jcode-tui/src/tui/ui_messages/system_notice.rs
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedScheduledSessionMessage {
    task: String,
    working_dir: Option<String>,
    relevant_files: Option<String>,
    branch: Option<String>,
    background: Option<String>,
    success_criteria: Option<String>,
    scheduled_by_session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedScheduledToolMessage {
    task: String,
    when: String,
    id: Option<String>,
    working_dir: Option<String>,
    relevant_files: Option<String>,
    target: Option<String>,
}

fn parse_prefixed_value(line: &str, prefix: &str) -> Option<String> {
    line.trim()
        .strip_prefix(prefix)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn push_card_section(
    content: &mut Vec<Line<'static>>,
    label: &str,
    value: Option<&str>,
    inner_width: usize,
    label_style: Style,
    body_style: Style,
) {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return;
    };

    if !content.is_empty() {
        content.push(Line::from(""));
    }
    content.push(Line::from(Span::styled(label.to_string(), label_style)));
    for chunk in split_by_display_width(value, inner_width) {
        content.push(Line::from(Span::styled(chunk, body_style)));
    }
}

fn parse_scheduled_session_message(content: &str) -> Option<ParsedScheduledSessionMessage> {
    let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = normalized.lines().map(str::trim);
    if lines.next()? != "[Scheduled task]" {
        return None;
    }
    let due_line = lines.next()?.trim();
    if !due_line.starts_with("A scheduled task for this session is now due.") {
        return None;
    }

    let mut parsed = ParsedScheduledSessionMessage {
        task: String::new(),
        working_dir: None,
        relevant_files: None,
        branch: None,
        background: None,
        success_criteria: None,
        scheduled_by_session: None,
    };

    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(value) = parse_prefixed_value(line, "Task: ") {
            parsed.task = value;
        } else if let Some(value) = parse_prefixed_value(line, "Working directory: ") {
            parsed.working_dir = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Relevant files: ") {
            parsed.relevant_files = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Branch: ") {
            parsed.branch = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Background: ") {
            parsed.background = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Success criteria: ") {
            parsed.success_criteria = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Scheduled by session: ") {
            parsed.scheduled_by_session = Some(value);
        }
    }

    if parsed.task.is_empty() {
        return None;
    }

    Some(parsed)
}

pub(super) fn render_scheduled_session_message(
    msg: &DisplayMessage,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    let parsed = parse_scheduled_session_message(&msg.content)?;
    let centered = markdown::center_code_blocks();
    let max_box_width = if centered {
        (width.saturating_sub(4) as usize).min(96)
    } else {
        (width.saturating_sub(2) as usize).min(88)
    }
    .max(20);
    let inner_width = max_box_width.saturating_sub(4).max(1);

    let border_style = Style::default().fg(rgb(120, 180, 255));
    let status_style = Style::default().fg(rgb(186, 220, 255)).bold();
    let label_style = Style::default().fg(dim_color());
    let body_style = Style::default().fg(rgb(225, 232, 245));
    let meta_style = Style::default().fg(rgb(170, 200, 255));

    let mut box_content = vec![Line::from(Span::styled(
        "This scheduled task is now active in this session.",
        status_style,
    ))];
    push_card_section(
        &mut box_content,
        "Task",
        Some(&parsed.task),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Working directory",
        parsed.working_dir.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Relevant files",
        parsed.relevant_files.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Branch",
        parsed.branch.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Background",
        parsed.background.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Success criteria",
        parsed.success_criteria.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Created by",
        parsed.scheduled_by_session.as_deref(),
        inner_width,
        label_style,
        meta_style,
    );

    let mut lines = render_rounded_box(
        width_stable_system_title("⏰ scheduled task due", "scheduled task due"),
        box_content,
        max_box_width,
        border_style,
    );
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    Some(lines)
}

fn parse_scheduled_tool_message(msg: &DisplayMessage) -> Option<ParsedScheduledToolMessage> {
    let task = msg
        .title
        .as_deref()?
        .strip_prefix("scheduled: ")?
        .trim()
        .to_string();
    if task.is_empty() {
        return None;
    }

    let normalized = msg.content.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = normalized.lines().map(str::trim);
    let first_line = lines.next()?.trim();

    let (when, id) = if let Some(rest) = first_line.strip_prefix("Scheduled task '") {
        let (_task_in_line, when_part) = rest.split_once("' for ")?;
        if let Some((when, id_part)) = when_part.rsplit_once(" (id: ") {
            (
                when.trim().to_string(),
                id_part.strip_suffix(')').map(str::trim).map(str::to_string),
            )
        } else {
            (when_part.trim().to_string(), None)
        }
    } else {
        let rest = first_line.strip_prefix("Scheduled ambient task ")?;
        let (id, when) = rest.split_once(" for ")?;
        (when.trim().to_string(), Some(id.trim().to_string()))
    };

    let mut working_dir = None;
    let mut relevant_files = None;
    let mut target = None;
    for line in lines {
        if let Some(value) = parse_prefixed_value(line, "Working directory: ") {
            working_dir = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Relevant files: ") {
            relevant_files = Some(value);
        } else if let Some(value) = parse_prefixed_value(line, "Target: ") {
            target = Some(value);
        }
    }

    Some(ParsedScheduledToolMessage {
        task,
        when,
        id,
        working_dir,
        relevant_files,
        target,
    })
}

pub(super) fn render_scheduled_tool_message(
    msg: &DisplayMessage,
    width: u16,
) -> Option<Vec<Line<'static>>> {
    let parsed = parse_scheduled_tool_message(msg)?;
    let centered = markdown::center_code_blocks();
    let max_box_width = if centered {
        (width.saturating_sub(4) as usize).min(96)
    } else {
        (width.saturating_sub(2) as usize).min(88)
    }
    .max(20);
    let inner_width = max_box_width.saturating_sub(4).max(1);

    let border_style = Style::default().fg(rgb(140, 180, 255));
    let status_style = Style::default().fg(rgb(186, 220, 255)).bold();
    let label_style = Style::default().fg(dim_color());
    let body_style = Style::default().fg(rgb(225, 232, 245));
    let meta_style = Style::default().fg(rgb(170, 200, 255));

    let mut box_content = vec![Line::from(Span::styled(
        format!("Will run {}.", parsed.when),
        status_style,
    ))];
    push_card_section(
        &mut box_content,
        "Task",
        Some(&parsed.task),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Target",
        parsed.target.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Working directory",
        parsed.working_dir.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Relevant files",
        parsed.relevant_files.as_deref(),
        inner_width,
        label_style,
        body_style,
    );
    push_card_section(
        &mut box_content,
        "Task id",
        parsed.id.as_deref(),
        inner_width,
        label_style,
        meta_style,
    );

    let mut lines = render_rounded_box(
        width_stable_system_title("⏰ scheduled", "scheduled"),
        box_content,
        max_box_width,
        border_style,
    );
    if centered {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    Some(lines)
}
