// Purpose: Collapse long notification bodies and normalize delivered file or peer notices during restore.
// Invariants: Keep the full body available for expansion and preserve unrecognized user prose.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// └── crates/jcode-tui/src/tui/ui.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/agent_completion.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
use crate::protocol::NotificationType;
#[path = "remote_notifications_presentation.rs"]
mod presentation;
pub(super) use presentation::file_activity_stack_message;
use presentation::present_swarm_notification_inner;
pub(super) use presentation::swarm_delivery_display_message;

use crate::tui::ui::capitalize;

mod content;
use content::*;
pub(super) use content::{
    FileActivityEdit, SwarmNotificationPresentation, parse_file_activity_notice,
    stack_file_activity_edit,
};

pub(super) fn present_swarm_notification(
    sender: &str,
    notification_type: &NotificationType,
    message: &str,
    compact: bool,
) -> SwarmNotificationPresentation {
    let mut presentation =
        present_swarm_notification_inner(sender, notification_type, message, compact);
    if let NotificationType::Message { scope, tldr, .. } = notification_type
        && scope.as_deref() == Some("swarm")
        && let Some(content) = completion_notice_content(message.trim(), tldr.as_deref())
    {
        if let Some(parsed) = jcode_tui_messages::parse_collapsible_swarm_content(&content) {
            presentation.status_notice =
                format!("{} · {}", presentation.status_notice, parsed.tldr);
        }
        presentation.message = content;
        return presentation;
    }
    // Sender-provided tldr: store the full body but render it collapsed to the
    // tldr line with an expand control. The status line shows the tldr too.
    if let NotificationType::Message {
        tldr: Some(tldr), ..
    } = notification_type
    {
        let tldr = jcode_tui_messages::swarm_preview_line(
            tldr,
            jcode_tui_messages::SWARM_INLINE_BODY_MAX_CHARS,
        );
        if !tldr.is_empty() && !presentation.message.trim().is_empty() {
            presentation.status_notice = format!("{} · {}", presentation.status_notice, tldr);
            presentation.message =
                jcode_tui_messages::encode_collapsible_swarm_content(&tldr, &presentation.message);
        }
    }
    // Never render long agent prose inline: anything beyond one short row is
    // collapsed behind a derived one-row preview, expandable on demand.
    if collapses_to_one_row(notification_type) {
        presentation.message =
            jcode_tui_messages::collapse_long_swarm_content(&presentation.message);
    }
    presentation
}

/// Notification kinds whose transcript body is agent-authored prose that
/// should never render as more than one row by default. Plan, await and
/// background-task notices have their own compact renderers.
fn collapses_to_one_row(notification_type: &NotificationType) -> bool {
    match notification_type {
        NotificationType::Message { scope, .. } => !matches!(
            scope.as_deref(),
            Some("plan" | "background_task" | "swarm_await")
        ),
        NotificationType::SharedContext { .. } => true,
        NotificationType::FileConflict { .. } => false,
    }
}

/// Full underlying body of swarm display content, collapsed or not.
#[cfg(test)]
pub(super) fn swarm_display_full_body(content: &str) -> &str {
    match jcode_tui_messages::parse_collapsible_swarm_content(content) {
        Some(parsed) if !parsed.body.trim().is_empty() => parsed.body.trim(),
        Some(parsed) => parsed.tldr.trim(),
        None => content.trim(),
    }
}

pub(super) fn typed_file_activity_display_message(
    content: &str,
) -> Option<crate::tui::DisplayMessage> {
    let stack = parse_file_activity_notice(content)?;
    Some(file_activity_stack_message(&stack, false))
}

/// Restore the same compact presentation for model-facing file notices that
/// older transcripts saved without the structured notification payload.
pub(super) fn file_activity_delivery_display_message(
    content: &str,
) -> Option<crate::tui::DisplayMessage> {
    let trimmed = content.trim();
    if trimmed.starts_with("⚠ File activity: ")
        && let Some(stack) = parse_file_activity_notice(trimmed)
    {
        return Some(file_activity_stack_message(&stack, false));
    }
    let rest = trimmed
        .strip_prefix("⚠️ File activity: ")
        .or_else(|| trimmed.strip_prefix("⚠ File activity: "))?;
    let (path, activity) = if let Some((path, rest)) = rest.split_once(" \u{2014} ") {
        // Current wire format includes a scope (overlapping/nearby) segment.
        let (_, activity) = rest.split_once(" \u{2014} ")?;
        (path, activity)
    } else {
        // Older messages used a hyphen and had no scope segment.
        rest.split_once(" - ")?
    };
    let (sender, activity) = activity.split_once(' ')?;
    let activity = activity
        .strip_prefix("previously ")
        .or_else(|| activity.strip_prefix("just "))?;
    if sender.is_empty() || sender.contains(char::is_whitespace) {
        return None;
    }
    let (operation, tail) = activity.split_once(" this file")?;
    let tail = tail
        .strip_prefix(" you previously worked with")
        .unwrap_or(tail);
    let summary = tail
        .strip_prefix(": ")
        .map(|value| value.split(" \u{2014} intent: ").next().unwrap_or(value));
    let preview = format_file_activity_message_compact(path, operation, summary).replace('`', "");
    Some(crate::tui::DisplayMessage::swarm(
        format!("File activity · {}", compact_swarm_session_label(sender)),
        jcode_tui_messages::encode_collapsible_swarm_content(&preview, trimmed),
    ))
}

/// Rewrite user/system transcript rows that are really delivered swarm
/// messages into one-row swarm rows. Used for restored history, where the
/// original notification card is not available.
pub(super) fn normalize_swarm_delivery_messages(messages: &mut [crate::tui::DisplayMessage]) {
    for message in messages.iter_mut() {
        if message.role == "file_activity" {
            if let Some(stack) = parse_file_activity_notice(&message.content) {
                *message = file_activity_stack_message(&stack, false);
            } else {
                message.role = "system".to_string();
            }
            continue;
        }
        if !matches!(message.role.as_str(), "user" | "system" | "background_task") {
            continue;
        }
        if message.role == "system"
            && let Some(activity) = file_activity_delivery_display_message(&message.content)
        {
            *message = activity;
            continue;
        }
        if let Some(swarm) = swarm_delivery_display_message(&message.content) {
            *message = swarm;
        }
    }
}

#[cfg(test)]
mod file_activity_tests;
#[cfg(test)]
mod tests;
