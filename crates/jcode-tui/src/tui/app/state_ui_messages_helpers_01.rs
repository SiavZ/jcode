// Purpose: Load local compacted rows, check live task ownership and rank reconnect notices.
// Invariants: Reject stale task owners and give resume directives priority over ordinary reload notices.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_helpers_01.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/background/model.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages_compacted_history.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_paging.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// Purpose: Keep state ui messages helpers in bounded source units.
impl App {

    fn apply_local_compacted_history_window(&mut self, visible_messages: usize) {
        let (rendered_messages, images, compacted_info) =
            crate::session::render_messages_and_images_with_compacted_history(
                &self.session,
                visible_messages,
            );
        let Some(compacted_info) = compacted_info else {
            return;
        };
        let display_messages = rendered_messages
            .into_iter()
            .map(|msg| DisplayMessage {
                role: msg.role,
                content: msg.content,
                tool_calls: msg.tool_calls,
                duration_secs: None,
                title: None,
                tool_data: msg.tool_data,
            })
            .collect();
        self.apply_compacted_history_window(
            display_messages,
            images,
            compacted_info.total_messages,
            compacted_info.visible_messages,
            compacted_info.remaining_messages,
            compacted_info.hidden_user_prompts,
        );
    }
}


/// Running for `session_id` with a live owner: a status file left behind by a
/// crashed owner is history, not proof that the task still runs.
fn running_background_status_for(
    status: &crate::background::TaskStatusFile,
    session_id: &str,
) -> bool {
    let owner = if status.detached {
        status.pid
    } else {
        status.owner_pid.or(status.pid)
    };
    status.session_id == session_id
        && status.status == crate::bus::BackgroundTaskStatus::Running
        && owner.is_some_and(|pid| {
            pid != 0 && pid <= i32::MAX as u32 && crate::platform::is_process_running(pid)
        })
}


/// 1 = UI-only reconnect/reload notice, 2 = resume directive/summary.
fn reload_notice_rank(message: &DisplayMessage) -> Option<u8> {
    if message.role != "system" || message.title.is_some() || !message.tool_calls.is_empty() {
        return None;
    }
    let content = message.content.as_str();
    if content.starts_with("✓ Reconnected successfully")
        || content.starts_with("Reload complete - continuing")
    {
        return Some(1);
    }
    let stripped = content.strip_prefix("[auto] ").unwrap_or(content);
    if content.starts_with("[auto] Your session was interrupted by a server reload")
        || stripped.starts_with("Reload succeeded (")
        || stripped.starts_with("Reload complete.")
    {
        return Some(2);
    }
    None
}
