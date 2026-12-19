// Purpose: Convert a complete path-only composer into attachments or normalized paths.
// Invariants: Require the entire list to decode before replacing it with image attachments.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// └── external: base64 [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/drops.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
use super::*;

/// Terminal emulators normally send file drops as bracketed paste, but some send
/// the path as ordinary key events. Prepare a complete path-only composer before
/// command/skill routing: attach images, or resolve quoting for ordinary files.
pub(in crate::tui::app) fn promote_dropped_images(app: &mut App) -> bool {
    if attach_dropped_images(app) {
        return true;
    }
    let Some(paths) = parse_dropped_paths(&app.input) else {
        return false;
    };
    let normalized = paths
        .iter()
        .map(|path| format_dropped_path(path, paths.len() > 1))
        .collect::<Vec<_>>()
        .join(" ");
    if normalized == app.input {
        return false;
    }
    app.remember_input_undo_state();
    app.input = normalized;
    app.cursor_pos = app.input.len();
    app.reset_tab_completion();
    true
}

pub(super) fn attach_dropped_images(app: &mut App) -> bool {
    let Some(images) = dropped_image_files(&app.input) else {
        return false;
    };
    let count = images.len();
    app.input.clear();
    app.cursor_pos = 0;
    for (media_type, data) in images {
        attach_image(
            app,
            media_type,
            base64::engine::general_purpose::STANDARD.encode(data),
        );
    }
    app.set_status_notice(format!(
        "Dropped {count} image{}",
        if count == 1 { "" } else { "s" }
    ));
    true
}
