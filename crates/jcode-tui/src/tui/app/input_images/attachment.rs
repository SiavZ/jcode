// Purpose: Insert a clipboard or dropped image at the active caret.
// Invariants: Replace selected text once and register the inserted marker with its payload index.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/hooks.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// └── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
use super::App;

pub(in crate::tui::app) fn attach_image(app: &mut App, media_type: String, base64_data: String) {
    app.cancel_prompt_history_search();
    app.rewind_ui.last_empty_escape = None;
    let size_kb = base64_data.len() / 1024;
    app.ensure_input_image_markers();
    // Selection replacement records one undo step for the entire paste.
    if !app.replace_input_selection_for_insert() {
        app.remember_input_undo_state();
    }
    app.pending_images.push((media_type.clone(), base64_data));
    let placeholder = crate::tui::attachment::marker(&media_type, app.pending_images.len());
    let at = app.cursor_pos;
    app.input.insert_str(at, &placeholder);
    app.cursor_pos += placeholder.len();
    app.input_images_inserted(at, placeholder.len(), Some(app.pending_images.len()));
    crate::tui::app::input::ComposerHooks::sync_model_picker_preview_from_input(app);
    app.set_status_notice(format!("Pasted {} ({} KB)", media_type, size_kb));
}
