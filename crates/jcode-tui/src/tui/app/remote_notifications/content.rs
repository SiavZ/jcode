// Purpose: Parse completion handoffs and peer edits and compact recognized message prefixes.
// Invariants: Reject invalid counts and merge edits only when sender and path match.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// └── crates/jcode-tui/src/tui/ui.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// └── crates/jcode-tui/src/tui/app/session_fields.rs
use crate::protocol::NotificationType;
use crate::tui::ui::capitalize;
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui::app) struct SwarmNotificationPresentation {
    pub title: String,
    pub message: String,
    pub status_notice: String,
}

pub(super) fn compact_swarm_session_label(session: &str) -> String {
    crate::id::extract_session_name(session)
        .unwrap_or(session)
        .to_string()
}

fn compact_swarm_summary(summary: &str) -> String {
    summary.replace(", ", " · ")
}

pub(super) fn strip_message_prefix<'a>(message: &'a str, prefix: &str) -> Option<&'a str> {
    message.strip_prefix(prefix).map(str::trim)
}

pub(super) fn compact_direct_message_body(message: &str) -> String {
    if let Some((_, body)) = message
        .strip_prefix("DM from ")
        .and_then(|rest| rest.split_once(": "))
    {
        return body.trim().to_string();
    }
    message.to_string()
}

pub(super) fn compact_channel_message_body(message: &str) -> String {
    if let Some((_, body)) = message
        .strip_prefix('#')
        .and_then(|rest| rest.split_once(": "))
    {
        return body.trim().to_string();
    }
    message.to_string()
}

pub(super) fn compact_broadcast_message_body(message: &str) -> String {
    if let Some((_, body)) = message
        .strip_prefix("broadcast from ")
        .and_then(|rest| rest.split_once(": "))
    {
        return body.trim().to_string();
    }
    message.to_string()
}

pub(super) fn compact_plan_message_body(message: &str) -> String {
    if message.starts_with("Plan updated by ")
        && message.ends_with(')')
        && let Some(summary) = message.rsplit_once(" (").map(|(_, summary)| summary)
    {
        return compact_swarm_summary(summary.trim_end_matches(')'));
    }

    if let Some(rest) = strip_message_prefix(message, "Plan updated: task '")
        && let Some((task_id, assignee)) = rest.split_once("' assigned to ")
    {
        return format!(
            "Assigned {} → {}",
            task_id.trim(),
            compact_swarm_session_label(assignee.trim_end_matches('.').trim())
        );
    }

    if let Some(rest) = strip_message_prefix(message, "Plan approved by coordinator: ")
        && let Some((count, proposer)) = rest.split_once(" items added from ")
    {
        return format!(
            "Approved {} items from {}",
            count.trim(),
            compact_swarm_session_label(proposer.trim_end_matches('.').trim())
        );
    }

    if let Some(summary) = message
        .strip_prefix("Plan attached to this session (")
        .and_then(|rest| rest.strip_suffix(")."))
    {
        return format!("Attached · {}", compact_swarm_summary(summary));
    }

    message.to_string()
}

pub(super) fn compact_swarm_path(path: &str) -> String {
    let trimmed = path.trim();
    let parts: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();

    if parts.len() <= 4 {
        trimmed.to_string()
    } else {
        format!("…/{}", parts[parts.len() - 4..].join("/"))
    }
}

pub(super) fn sanitize_code_fence_content(text: &str) -> String {
    text.replace("```", "``\u{200b}`")
}

fn file_activity_summary_line(operation: &str, summary: Option<&str>) -> String {
    summary
        .map(str::trim)
        .filter(|summary| !summary.is_empty())
        .map(capitalize)
        .unwrap_or_else(|| capitalize(operation))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Single-line file-activity preview in every notifications mode. Intent and
/// diff details live behind the explicit expand control, never inline by default.
pub(super) fn format_file_activity_message_compact(
    path: &str,
    operation: &str,
    summary: Option<&str>,
) -> String {
    format!(
        "`{}` · {}",
        compact_swarm_path(path),
        file_activity_summary_line(operation, summary)
    )
}

/// One peer edit shown in a file-activity row. Consecutive edits stack into a
/// single transcript row instead of adding a row each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui::app) struct FileActivityEdit {
    pub sender: String,
    pub path: String,
    pub operation: String,
    pub intent: Option<String>,
    pub summary: Option<String>,
    pub detail: Option<String>,
    /// `(added, removed)` lines, when the server reported them.
    pub delta: Option<(u64, u64)>,
    pub edits: u32,
}

pub(super) fn parse_file_activity_count<T: std::str::FromStr>(text: &str) -> Option<T>
where
    T::Err: std::fmt::Display,
{
    match text.parse() {
        Ok(count) => Some(count),
        Err(error) => {
            crate::logging::debug(&format!("Invalid file activity count: {error}"));
            None
        }
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

impl FileActivityEdit {
    pub(in crate::tui::app) fn from_notification(
        sender: &str,
        notification_type: &NotificationType,
    ) -> Option<Self> {
        let NotificationType::FileConflict {
            path,
            operation,
            intent,
            summary,
            detail,
            added,
            removed,
        } = notification_type
        else {
            return None;
        };
        Some(Self {
            sender: sender.to_string(),
            path: path.clone(),
            operation: operation.clone(),
            intent: non_empty(intent.as_deref()),
            summary: non_empty(summary.as_deref()),
            detail: non_empty(detail.as_deref()),
            delta: added.zip(*removed),
            edits: 1,
        })
    }

    pub(super) fn is_conflict(&self) -> bool {
        self.operation.to_ascii_lowercase().contains("conflict")
            || self.summary.as_deref().is_some_and(|value| {
                let value = value.to_ascii_lowercase();
                value.contains("conflict") || value.contains("concurrent")
            })
    }

    /// `+3 -1`, or the tool's own summary when the server sent no counts.
    pub(super) fn change_label(&self) -> String {
        match self.delta {
            Some((added, removed)) => format!("+{added} -{removed}"),
            None => file_activity_summary_line(&self.operation, self.summary.as_deref()),
        }
    }
}

/// Add `edit` to a stack, folding repeated edits by one agent to one file.
pub(in crate::tui::app) fn stack_file_activity_edit(
    stack: &mut Vec<FileActivityEdit>,
    edit: FileActivityEdit,
) {
    let Some(existing) = stack
        .iter_mut()
        .find(|existing| existing.sender == edit.sender && existing.path == edit.path)
    else {
        stack.push(edit);
        return;
    };
    existing.delta = match (existing.delta, edit.delta) {
        (Some((a, r)), Some((added, removed))) => Some((a + added, r + removed)),
        _ => None,
    };
    existing.edits += edit.edits;
    existing.operation = edit.operation;
    existing.summary = edit.summary;
    if edit.intent.is_some() {
        existing.intent = edit.intent;
    }
    if edit.detail.is_some() {
        existing.detail = edit.detail;
    }
}

/// Parse one entry of the model-facing notice:
/// `agent edited path +3-1 [x2] [L4-9] [overlap] [earlier][: intent]`.
fn parse_file_activity_notice_entry(line: &str) -> Option<FileActivityEdit> {
    let (sender, rest) = line.trim().split_once(' ')?;
    let (operation, rest) = rest.split_once(' ')?;
    if sender.is_empty() || !matches!(operation, "edited" | "wrote") {
        return None;
    }
    // The counts are the first ` +A-R` token, so paths may contain spaces.
    let (path, added, removed, after) = rest.match_indices(" +").find_map(|(at, _)| {
        let counts = &rest[at + 2..];
        let end = counts.find([' ', ':']).unwrap_or(counts.len());
        let (added, removed) = counts[..end].split_once('-')?;
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        (digits(added) && digits(removed) && at > 0)
            .then(|| (&rest[..at], added, removed, &counts[end..]))
    })?;
    let (facts, tail) = match after.find(": ") {
        Some(at) => (&after[..at], &after[at..]),
        None => (after, ""),
    };
    let edits = facts
        .split_whitespace()
        .find_map(|fact| fact.strip_prefix('x'))
        .and_then(parse_file_activity_count)
        .unwrap_or(1);
    Some(FileActivityEdit {
        sender: compact_swarm_session_label(sender),
        path: path.to_string(),
        operation: operation.to_string(),
        intent: non_empty(tail.strip_prefix(": ")),
        summary: None,
        detail: None,
        delta: Some((
            parse_file_activity_count(added)?,
            parse_file_activity_count(removed)?,
        )),
        edits,
    })
}

/// Parse a delivered model-facing file-activity notice (one or many entries).
/// The notice has no prefix. Live deliveries are identified by their
/// `file_activity` display role in both live delivery and restored history.
pub(in crate::tui::app) fn parse_file_activity_notice(
    content: &str,
) -> Option<Vec<FileActivityEdit>> {
    let content = content.trim();
    // Notices delivered before the prefix was dropped.
    let legacy = content.strip_prefix("⚠ File activity: ");
    let rest = legacy.unwrap_or(content);
    let parse_entry = |line: &str| {
        parse_file_activity_notice_entry(line).or_else(|| {
            // The earlier dense format omitted the verb, but carried a
            // prefix. Only try that shape for explicitly prefixed history.
            legacy?;
            let (sender, rest) = line.split_once(' ')?;
            parse_file_activity_notice_entry(&format!("{sender} edited {rest}"))
        })
    };
    let mut lines = rest.lines();
    let first = lines.next()?;
    let mut stack = vec![parse_entry(first)?];
    for line in lines {
        stack_file_activity_edit(&mut stack, parse_entry(line)?);
    }
    Some(stack)
}

/// A worker completion handoff generated by the server
/// (`Agent <name> <status>\n\n<details>`).
pub(super) struct CompletionNotice<'a> {
    pub(super) sender: &'a str,
    /// `None` for a normal finish, otherwise the abnormal outcome.
    outcome: Option<&'static str>,
    details: &'a str,
}

/// Match the generated envelope, not arbitrary user prose about agents.
pub(super) fn parse_completion_notice(trimmed: &str) -> Option<CompletionNotice<'_>> {
    let rest = trimmed.strip_prefix("Agent ")?;
    let (intro, details) = rest.split_once("\n\n")?;
    let (sender, status) = intro.split_once(' ')?;
    let outcome = match status {
        "finished their work and is ready for more." | "completed their work." => None,
        "finished with status failed." => Some("failed"),
        "stopped." => Some("stopped"),
        "crashed while working." => Some("crashed"),
        _ => return None,
    };
    if sender.is_empty()
        || !(details.starts_with("Recent output (automatically captured):\n")
            || details.starts_with("No recent assistant output was captured. ")
            || details.starts_with("Lane plan:\n")
            || details.starts_with("Final response:\n"))
    {
        return None;
    }
    Some(CompletionNotice {
        sender,
        outcome,
        details,
    })
}

/// `lane 1/2` for the worker's lane, `lane 1/2 +1` when it holds several.
fn completion_lane_label(details: &str) -> Option<String> {
    let plan = details.strip_prefix("Lane plan:\n")?;
    let plan = plan.split("\n\nFinal response:\n").next().unwrap_or(plan);
    let mut lanes = plan.lines().filter_map(|line| {
        let line = line.trim();
        if line.starts_with("- ") {
            return None;
        }
        let (name, progress) = line.strip_suffix(" completed")?.rsplit_once(": ")?;
        let name = match name
            .strip_prefix("Phase ")
            .and_then(|rest| rest.split_once(" · "))
        {
            Some((number, name)) if number.bytes().all(|b| b.is_ascii_digit()) => name,
            _ => name,
        };
        Some(format!("{} {}", name.trim(), progress.trim()))
    });
    let first = lanes.next()?;
    Some(match lanes.count() {
        0 => first,
        more => format!("{first} +{more}"),
    })
}

/// First line of what the worker actually said, if anything was captured.
fn completion_response_line(details: &str) -> Option<String> {
    let response = details
        .split_once("Final response:\n")
        .or_else(|| details.split_once("Recent output (automatically captured):\n"))?
        .1;
    let line = jcode_tui_messages::swarm_preview_line(response, usize::MAX);
    (!line.is_empty()
        && line != "No final assistant response was captured."
        && line != "No report captured.")
        .then_some(line)
}

/// Collapsed transcript content for a completion handoff. The row already
/// leads with the agent's emoji, so the preview names the lane and its
/// progress, then what the worker reported, instead of repeating the same
/// generic sentence for every finished turn. The full handoff stays behind the
/// expand control.
pub(super) fn completion_notice_content(trimmed: &str, tldr: Option<&str>) -> Option<String> {
    let notice = parse_completion_notice(trimmed)?;
    let summary = tldr
        .map(|tldr| jcode_tui_messages::swarm_preview_line(tldr, usize::MAX))
        .filter(|tldr| !tldr.is_empty())
        .or_else(|| completion_response_line(notice.details));
    let parts: Vec<String> = [
        completion_lane_label(notice.details),
        notice.outcome.map(str::to_string),
        summary,
    ]
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        return None;
    }
    let preview = jcode_tui_messages::swarm_preview_line(
        &parts.join(" · "),
        jcode_tui_messages::SWARM_INLINE_BODY_MAX_CHARS,
    );
    Some(jcode_tui_messages::encode_collapsible_swarm_content(
        &preview, trimmed,
    ))
}
