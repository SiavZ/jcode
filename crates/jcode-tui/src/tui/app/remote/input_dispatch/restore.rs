// Purpose: Put an unsent prompt back in the composer and its echo back in the transcript.
// Invariants: Restore the draft with its images and pastes, and never add a second copy of a visible echo.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/restore.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/turn_fields.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/input_dispatch/restore.rs
// └── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
use super::*;

pub(in crate::tui::app) fn restore_prepared_remote_input(
    app: &mut App,
    prepared: input::PreparedInput,
) {
    crate::logging::info(&format!(
        "RECOVERY_DRAFT_RESTORED session_id={:?} request_id={:?} content_bytes={} images={}",
        app.remote_session_id,
        app.current_message_id,
        prepared.raw_input.len(),
        prepared.images.len()
    ));
    app.input = prepared.raw_input;
    app.pending_images = prepared.images;
    app.input_image_markers = prepared.image_markers;
    app.pasted_contents = prepared.pasted_contents;
    app.ensure_input_image_markers();
    app.cursor_pos = app.input.len();
}

/// Restore a prepared prompt that was never delivered. An empty composer takes
/// it back exactly, keeping owned image markers and paste storage. A newer
/// draft is kept, and the prompt is recovered through the failover payload path.
pub(in crate::tui::app) fn restore_undelivered_prepared_input(
    app: &mut App,
    prepared: input::PreparedInput,
) {
    app.restore_complete_prepared_draft(prepared);
}

pub(in crate::tui::app) fn history_matches_pending_startup_prompt(app: &App) -> bool {
    if !app.submit_input_on_startup || !app.pending_images.is_empty() || app.input.trim().is_empty()
    {
        return false;
    }

    app.display_messages()
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .is_some_and(|message| message.content == app.input)
}

/// Restore the visible user turn for a startup prompt that was sent before the
/// bootstrap History payload arrived. History replaces all display messages,
/// and the server does not emit a separate user-message event for this request.
pub(in crate::tui::app) fn restore_pending_startup_prompt_echo(app: &mut App) {
    let Some(prompt) = app.pending_startup_prompt_echo.take() else {
        return;
    };
    let already_visible = app
        .display_messages()
        .iter()
        .rev()
        .find(|message| message.role == "user")
        .is_some_and(|message| message.content == prompt);
    if !already_visible {
        app.push_display_message(DisplayMessage::user(prompt));
    }
}
