// Purpose: Convert protocol members into gallery entries with icons, wait notes, activity and todo progress.
// Invariants: Keep lifecycle state unchanged. An explicit wait masks older activity only for active members.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// └── crates/jcode-tui-render/src/swarm_gallery.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// └── crates/jcode-tui/src/tui/info_widget_swarm_gallery_tests.rs
//! Adapter from swarm member status into the inline gallery layout.
//!
//! All presentation logic (status colors, role glyphs, age formatting, header,
//! sorting, layout config) lives in the shared
//! [`jcode_tui_render::swarm_gallery`] module so the live TUI and the
//! `swarm_gallery_live` demo render identically. This adapter only handles
//! turning a [`SwarmMemberStatus`] into a renderer-agnostic
//! [`GalleryMember`] (label + body lines).

use crate::protocol::SwarmMemberStatus;
use jcode_tui_render::swarm_gallery::{GalleryMember, humanize_age, is_active_status};

pub(super) fn member_label(member: &SwarmMemberStatus) -> String {
    member
        .friendly_name
        .clone()
        .unwrap_or_else(|| member.session_id.chars().take(8).collect())
}

/// Session icon (emoji) for a member, derived from its friendly name (session
/// names come from the shared `SESSION_NAMES` word list, e.g. "fox" -> 🦊).
/// Falls back to `None` when the name is unknown so the strip shows the name.
pub(super) fn member_icon(member: &SwarmMemberStatus) -> Option<String> {
    let name = member.friendly_name.as_deref()?;
    let icon = crate::id::session_icon(name);
    if icon == "💫" {
        // Unknown word: don't show the generic fallback, keep the name.
        None
    } else {
        Some(icon.to_string())
    }
}

/// Age marker appended to member bodies, e.g. "· 7s ago" or "· now".
/// `humanize_age` already yields "now" for fresh updates, which reads wrong
/// with an "ago" suffix.
fn age_marker(age: u64) -> String {
    let human = humanize_age(age);
    if human == "now" {
        "· now".to_string()
    } else {
        format!("· {human} ago")
    }
}

/// Display-only status. Explicit waits do not change worker lifecycle state.
pub(super) fn member_display_status(member: &SwarmMemberStatus) -> &str {
    if is_active_status(&member.status) && member.runtime.wait_reason.is_some() {
        "waiting"
    } else {
        &member.status
    }
}

pub(super) fn member_wait_note(member: &SwarmMemberStatus) -> Option<String> {
    if member_display_status(member) != "waiting" {
        return None;
    }
    let reason = member.runtime.wait_reason.as_deref()?;
    let mut note = reason
        .lines()
        .next()
        .unwrap_or("waiting")
        .trim()
        .to_string();
    if let Some(age) = member.runtime.wait_age_secs.filter(|age| *age >= 2) {
        note.push_str(&format!(" · {}", humanize_age(age)));
    }
    Some(note)
}

/// Show scoped waits before stale output, otherwise prefer streamed text.
pub(super) fn member_body(member: &SwarmMemberStatus) -> Vec<String> {
    if let Some(note) = member_wait_note(member) {
        return vec![note];
    }
    // Live streamed output wins: show the worker's in-progress assistant text.
    if let Some(tail) = member.output_tail.as_ref().filter(|t| !t.trim().is_empty()) {
        let mut body: Vec<String> = tail.lines().map(|l| l.to_string()).collect();
        if let Some(age) = member.status_age_secs {
            body.push(age_marker(age));
        }
        return body;
    }
    let mut body: Vec<String> = Vec::new();
    if let Some(detail) = member.detail.as_ref().filter(|d| !d.trim().is_empty()) {
        body.push(detail.clone());
    }
    if let Some(age) = member.status_age_secs {
        body.push(age_marker(age));
    }
    body
}

/// Convert swarm members into renderer-agnostic gallery members.
pub(crate) fn members_to_gallery(members: &[SwarmMemberStatus]) -> Vec<GalleryMember> {
    members
        .iter()
        .map(|member| GalleryMember {
            label: member_label(member),
            icon: member_icon(member),
            status: member_display_status(member).to_string(),
            task: member.task_label.clone(),
            role: member.role.clone(),
            body: member_body(member),
            sort_key: member.session_id.clone(),
            todo: member.todo_progress,
            model: member.runtime.model.clone(),
            provider: member.runtime.provider.clone(),
            auth_method: member.runtime.auth_method.clone(),
            effort: member.runtime.effort.clone(),
            elapsed_secs: member.runtime.elapsed_secs,
            context_tokens: member.runtime.context_tokens,
            context_limit: member.runtime.context_limit,
            output_tokens: member.runtime.output_tokens,
            todo_items: member
                .todo_items
                .iter()
                .map(|t| jcode_tui_render::swarm_gallery::GalleryTodo {
                    content: t.content.clone(),
                    status: t.status.clone(),
                    tool_intents: t
                        .tool_intents
                        .iter()
                        .map(|tool| jcode_tui_render::swarm_gallery::GalleryToolIntent {
                            tool_name: tool.tool_name.clone(),
                            intent: tool.intent.clone(),
                            status: tool.status.clone(),
                            progress: tool.progress.as_ref().map(|progress| {
                                (progress.current, progress.total, progress.unit.clone())
                            }),
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect()
}
