// Purpose: Classify messages for transcript spacing and swarm await handling.
// Invariants: Classification reads message content and never changes it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/message_kinds.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/kv_cache_footer.rs
// └── crates/jcode-tui/src/tui/ui_messages/swarm_await.rs
use super::*;

/// Cache diagnostics belong to the preceding message, not a new transcript block.
fn is_kv_cache_footer(msg: &DisplayMessage) -> bool {
    kv_cache_footer_body(msg).is_some()
}

/// Keep the same separator policy in full/incremental layout and overflow estimates.
pub(in crate::tui::ui) fn needs_message_separator(msg: &DisplayMessage) -> bool {
    let compact_reasoning = crate::config::config().display.compact_thinking
        && (msg.effective_role() == "reasoning"
            || (msg.effective_role() == "assistant" && starts_with_reasoning(&msg.content)));
    !matches!(msg.effective_role(), "tool" | "meta" | "swarm")
        && !compact_reasoning
        && !is_kv_cache_footer(msg)
}

pub(crate) fn is_routine_swarm_await_result(msg: &DisplayMessage) -> bool {
    let role = msg.effective_role();
    if !matches!(role, "system" | "background_task" | "swarm") {
        return false;
    }
    // Hosted workers report their own outcomes separately. A satisfied wait
    // only acknowledges the watch, not the success of the underlying work.
    if role == "background_task"
        && let Some(outcome) = hosted_swarm_wait_outcome(&msg.content)
    {
        return outcome == "satisfied";
    }
    let summary = if msg
        .content
        .trim_start()
        .starts_with("🐝 **Swarm await finished**")
    {
        compact_swarm_await_summary(&msg.content)
    } else if msg.title.as_deref() == Some("🐝 Swarm await") {
        msg.content.to_string()
    } else {
        return false;
    };
    let Some((_, statuses)) = summary.split_once(" matched · ") else {
        return false;
    };
    !summary.starts_with("recovered")
        && !summary.starts_with("timed out")
        && statuses.split(", ").all(|status| {
            status.split_once(' ').is_some_and(|(count, state)| {
                count.parse::<usize>().is_ok() && matches!(state, "ready" | "completed" | "running")
            })
        })
}

pub(crate) fn is_swarm_await_started(msg: &DisplayMessage) -> bool {
    matches!(msg.effective_role(), "system" | "background_task" | "swarm")
        && msg
            .content
            .trim_start()
            .starts_with("🐝 **Swarm await started**")
}

/// In `all` mode and restored history, thinking lives in assistant Markdown,
/// not a dedicated `reasoning` message. Use the explicit renderer sentinel,
/// never ordinary italic/bold prose, to identify that activity-stream prefix.
pub(in crate::tui::ui) fn starts_with_reasoning(content: &str) -> bool {
    content.trim_start().starts_with("*\u{2063}")
}
