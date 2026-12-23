// Purpose: Convert rendered messages and trim validated prefixes or bounded recent history for transmission.
// Invariants: Validate message and image fingerprints independently and rebase retained image anchors after truncation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state/history_window.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-protocol/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_state/history_window.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_delta.rs
// └── crates/jcode-app-core/src/server/history_paging.rs
use super::*;

/// Window canonical rendered entries, not raw provider messages. Images follow
/// their rendered entry and the synthetic marker occupies its own index.
pub(in crate::server) fn recent_history_window(
    mut messages: Vec<HistoryMessage>,
    images: Vec<crate::session::RenderedImage>,
    visible: usize,
) -> (
    Vec<HistoryMessage>,
    Vec<crate::session::RenderedImage>,
    crate::session::RenderedCompactedHistoryInfo,
) {
    let total = messages.len();
    let start = total.saturating_sub(visible.max(1));
    let archived_prompts = messages
        .iter()
        .filter(|message| {
            message.role == "system"
                && message
                    .content
                    .starts_with("Earlier conversation compacted - ")
        })
        .filter_map(|message| {
            let count = message
                .content
                .split("Hidden user prompts: ")
                .nth(1)?
                .split('.')
                .next()?;
            Some(count.parse::<usize>().unwrap_or(0))
        })
        .sum::<usize>();
    let is_prompt = |message: &&HistoryMessage| {
        matches!(message.role.as_str(), "user" | "jarvis_user")
            && !crate::session::is_attached_image_label_text(&message.content)
    };
    let excluded_prompts = messages[..start].iter().filter(is_prompt).count();
    let hidden_user_prompts = archived_prompts + excluded_prompts;
    let info = crate::session::RenderedCompactedHistoryInfo {
        total_messages: total,
        visible_messages: total - start,
        remaining_messages: start,
        hidden_user_prompts,
    };
    if start == 0 {
        return (messages, images, info);
    }
    messages = messages.split_off(start);
    messages.insert(0, HistoryMessage {
        response_stats: None,
        role: "system".to_owned(),
        content: format!("{}{start} older historical messages hidden. Showing {} of {total} messages. Scroll to the top to load more. Hidden user prompts: {hidden_user_prompts}.", crate::protocol::RECENT_HISTORY_MARKER_PREFIX, info.visible_messages),
        tool_calls: None,
        tool_data: None,
    });
    let visible_prompts = messages.iter().filter(is_prompt).count();
    let images = images
        .into_iter()
        .filter_map(|mut image| {
            match &mut image.anchor {
                Some(crate::session::RenderedImageAnchor::UserPrompt { ordinal }) => {
                    *ordinal = ordinal.checked_sub(excluded_prompts)?;
                    if *ordinal >= visible_prompts {
                        return None;
                    }
                }
                Some(crate::session::RenderedImageAnchor::ToolCall { id }) => {
                    if !messages.iter().any(|message| {
                        message
                            .tool_data
                            .as_ref()
                            .is_some_and(|tool| &tool.id == id)
                    }) {
                        return None;
                    }
                }
                None if image.history_message_index.is_none() => return None,
                None => {}
            }
            if let Some(index) = image.history_message_index {
                if index < start || index > total {
                    return None;
                }
                image.history_message_index = Some(index - start + 1);
            }
            Some(image)
        })
        .collect();
    (messages, images, info)
}

pub(super) fn apply_recent_history_base(
    messages: Vec<HistoryMessage>,
    images: Vec<crate::session::RenderedImage>,
    history_base: Option<crate::protocol::HistoryBase>,
    messages_base_count: Option<usize>,
) -> (Vec<HistoryMessage>, Vec<crate::session::RenderedImage>) {
    if messages_base_count.is_none()
        && let Some(visible) = history_base
            .filter(|base| base.count == 0)
            .and_then(|base| base.recent_messages)
    {
        let (messages, images, _) = recent_history_window(messages, images, visible);
        return (messages, images);
    }
    (messages, images)
}

/// Trim History to the messages after the client's verified prefix.
///
/// Returns the full list with `None` when no base was offered, the base is
/// longer than the transcript, or the fingerprint disagrees (rewind,
/// compaction, edited tool output, different session), so a stale client
/// prefix can never survive.
pub(in crate::server) fn apply_history_base(
    messages: Vec<HistoryMessage>,
    history_base: Option<crate::protocol::HistoryBase>,
) -> (Vec<HistoryMessage>, Option<usize>) {
    let Some(base) = history_base else {
        return (messages, None);
    };
    if base.count == 0 || base.count > messages.len() {
        return (messages, None);
    }
    let fingerprint = crate::protocol::history_prefix_fingerprint(
        messages[..base.count]
            .iter()
            .map(crate::protocol::HistoryMessageRef::from),
    );
    if fingerprint != base.fingerprint {
        crate::logging::info(&format!(
            "History base mismatch: count={}, sending full transcript of {} messages",
            base.count,
            messages.len()
        ));
        return (messages, None);
    }
    let mut messages = messages;
    let tail = messages.split_off(base.count);
    (tail, Some(base.count))
}

/// Omit History images the client already holds (matching fingerprint).
pub(in crate::server) fn apply_history_images_base(
    images: Vec<crate::session::RenderedImage>,
    history_base: Option<crate::protocol::HistoryBase>,
) -> (Vec<crate::session::RenderedImage>, bool) {
    let Some(expected) = history_base.and_then(|base| base.images_fingerprint) else {
        return (images, false);
    };
    if images.is_empty() || crate::protocol::history_images_fingerprint(&images) != expected {
        return (images, false);
    }
    (Vec::new(), true)
}

pub(super) fn rendered_to_history_message(msg: crate::session::RenderedMessage) -> HistoryMessage {
    HistoryMessage {
        response_stats: msg.response_stats,
        role: msg.role,
        content: msg.content,
        tool_calls: if msg.tool_calls.is_empty() {
            None
        } else {
            Some(msg.tool_calls)
        },
        tool_data: msg.tool_data,
    }
}
