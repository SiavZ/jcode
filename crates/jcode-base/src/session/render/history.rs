// Purpose: Select a turn-aligned history window and format persisted reasoning and synthetic reminders.
// Invariants: Protect short histories and single long turns, count genuine prompts and respect reasoning visibility settings.
// Outbound module/file tree:
// crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-base/src/session/render/tools.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// └── crates/jcode-todo-policy/src/messages.rs
// Inbound consuming file tree:
// crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/session/render/final_text_original.rs
// ├── crates/jcode-base/src/session/render/image_context_original.rs
// ├── crates/jcode-base/src/session/render/prompt_count_tests.rs
// └── crates/jcode-base/src/session/render/response_stats.rs
use super::*;

/// Format persisted reasoning/thinking text into the dim+italic markdown used
/// by the live streaming path. Each line is wrapped via the shared `reasoning_line_markup` so resumed
/// sessions render reasoning identically to how it streamed, terminated by a
/// blank line so following answer text renders as a normal paragraph.
///
/// Honors the active `reasoning_display` mode so re-rendered history (reload,
/// resume, remote sync, compaction-window expand) matches the live behavior:
/// - `Off`: persisted reasoning is hidden entirely.
/// - `Current`: only the *live* reasoning block is ever shown, so historical
///   reasoning is hidden on re-render (the live block already streamed and was
///   discarded once the model answered), matching the ephemeral live behavior.
/// - `Full`: every reasoning line is shown (classic behavior).
pub(super) fn format_reasoning_markup(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let mode = crate::config::config().display.reasoning_display();
    match mode {
        // In both `Off` and `Current` modes persisted reasoning is not re-rendered:
        // `Current` only ever shows the live block, which is discarded once the
        // model answers, so reloaded history shows no past reasoning.
        ReasoningDisplayMode::Off | ReasoningDisplayMode::Current => return String::new(),
        ReasoningDisplayMode::Full => {}
    }
    let mut out = String::new();
    for line in text.split('\n') {
        out.push_str(&jcode_render_core::reasoning_line_markup(line));
    }
    // Blank line terminates the reasoning block.
    out.push('\n');
    out
}

pub(super) fn is_internal_system_reminder(msg: &crate::session::StoredMessage) -> bool {
    msg.content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.trim_start()),
            _ => None,
        })
        .is_some_and(|text| {
            // Tagged auto-pokes still render as a system notice on reload.
            text.starts_with("<system-reminder>") && !crate::todo::is_auto_poke_message(text)
        })
}

/// True when a stored user message is a synthetic auto-poke continuation
/// (incomplete-todos poke or todo confidence summary). These are persisted as
/// `Role::User` so the model treats them as a normal continuation turn, but
/// the live UI never shows them as user prompts (it shows an "Auto-poking..."
/// notice instead). Re-rendered history must not resurrect them as the user's
/// "last prompt" after a reload/resume/remote attach, so they render with the
/// system role.
pub(super) fn is_auto_poke_user_message(msg: &crate::session::StoredMessage) -> bool {
    matches!(msg.role, Role::User)
        && msg.display_role.is_none()
        && msg
            .content
            .iter()
            .find_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .is_some_and(crate::todo::is_auto_poke_message)
}

/// Short user-facing stand-in for a synthetic gate continuation, when one
/// exists. `None` means render the stored text as-is.
pub(super) fn auto_poke_user_message_display_summary(
    msg: &crate::session::StoredMessage,
) -> Option<&'static str> {
    if !is_auto_poke_user_message(msg) {
        return None;
    }
    msg.content
        .iter()
        .find_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .and_then(crate::todo::auto_poke_display_summary)
}

fn stored_message_renders_visible_message(msg: &crate::session::StoredMessage) -> bool {
    if is_internal_system_reminder(msg) {
        return false;
    }

    msg.content.iter().any(|block| match block {
        ContentBlock::Text { text, .. } => !text.is_empty(),
        ContentBlock::ToolResult { .. } => true,
        _ => false,
    })
}

/// A compacted prefix is only truncated when it is genuinely large. Below this
/// many renderable messages we always show the whole prefix, even if the
/// `requested_visible` window is smaller, so short histories stay intact.
const COMPACTED_HISTORY_MIN_RENDERABLE_TO_TRUNCATE: usize = 80;

/// We never truncate a compacted prefix that contains this many user turns or
/// fewer. This guarantees a single very long turn (1 turn, possibly hundreds of
/// tool messages) is never cut off, and short multi-turn histories stay whole.
const COMPACTED_HISTORY_MIN_TURNS_TO_TRUNCATE: usize = 5;

pub(super) fn stored_message_is_user_turn(msg: &crate::session::StoredMessage) -> bool {
    if !matches!(msg.role, Role::User)
        || msg.has_context_display_role()
        || is_auto_poke_user_message(msg)
        || crate::session::is_scheduled_task_message(msg)
        || is_internal_system_reminder(msg)
    {
        return false;
    }
    // Tool results use the provider's user role, but render as tool cards,
    // not prompts. Join the visible text just as the renderer does, then use
    // the same legacy-wake classification as DisplayMessage::effective_role.
    let text: String = msg
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } if !is_attached_image_label_text(text) => {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect();
    !text.is_empty() && !crate::message::is_background_task_notification_content(&text)
}

pub(super) fn compacted_history_render_window(
    messages: &[crate::session::StoredMessage],
    compacted_count: usize,
    requested_visible: usize,
) -> (usize, RenderedCompactedHistoryInfo) {
    let compacted_count = compacted_count.min(messages.len());
    let compacted_prefix = &messages[..compacted_count];
    let total_renderable = compacted_prefix
        .iter()
        .filter(|msg| stored_message_renders_visible_message(msg))
        .count();
    let total_turns = compacted_prefix
        .iter()
        .filter(|msg| stored_message_is_user_turn(msg))
        .count();

    // Guardrails: only truncate when the prefix is BOTH very long AND has more
    // than a handful of turns. Otherwise show everything. This avoids cutting a
    // single long turn or a short multi-turn history.
    let must_show_all = total_renderable < COMPACTED_HISTORY_MIN_RENDERABLE_TO_TRUNCATE
        || total_turns <= COMPACTED_HISTORY_MIN_TURNS_TO_TRUNCATE;

    let visible_renderable = if must_show_all {
        total_renderable
    } else {
        requested_visible.min(total_renderable)
    };
    let remaining_renderable = total_renderable.saturating_sub(visible_renderable);

    let mut render_start_idx = if visible_renderable == 0 {
        compacted_count
    } else if remaining_renderable == 0 {
        0
    } else {
        let mut seen = 0usize;
        let mut start_idx = compacted_count;
        for (idx, msg) in compacted_prefix.iter().enumerate().rev() {
            if stored_message_renders_visible_message(msg) {
                seen += 1;
                if seen >= visible_renderable {
                    start_idx = idx;
                    break;
                }
            }
        }
        start_idx
    };

    // Snap the start back to a user-turn boundary so the visible window begins
    // at the start of a prompt. This keeps prompt numbering and turn grouping
    // coherent (we never render a half turn at the top).
    if render_start_idx > 0 && render_start_idx < compacted_count {
        let mut boundary = render_start_idx;
        while boundary > 0 && !stored_message_is_user_turn(&compacted_prefix[boundary]) {
            boundary -= 1;
        }
        if stored_message_is_user_turn(&compacted_prefix[boundary]) {
            render_start_idx = boundary;
        }
    }

    // Recompute visible/remaining/hidden after snapping so the reported counts
    // match what is actually rendered.
    let visible_renderable = compacted_prefix[render_start_idx..]
        .iter()
        .filter(|msg| stored_message_renders_visible_message(msg))
        .count();
    let remaining_renderable = total_renderable.saturating_sub(visible_renderable);
    let hidden_user_prompts = compacted_prefix[..render_start_idx]
        .iter()
        .filter(|msg| stored_message_is_user_turn(msg))
        .count();

    (
        render_start_idx,
        RenderedCompactedHistoryInfo {
            total_messages: total_renderable,
            visible_messages: visible_renderable,
            remaining_messages: remaining_renderable,
            hidden_user_prompts,
        },
    )
}
