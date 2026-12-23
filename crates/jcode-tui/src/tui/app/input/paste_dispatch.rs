// Purpose: Route text to active prompts, files, image URLs or collapsed composer pastes.
// Invariants: Handle SSH paths as text and keep mixed local drops in source order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-metadata/src/api_key_detect.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_workflow.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_guard.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/input_submission_limits.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// └── crates/jcode-tui/src/tui/dialog_ask.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/drop_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_544_paste_enter.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// └── crates/jcode-tui/src/tui/app/tests_turn_finalization.rs
use super::*;

impl DroppedFiles {
    /// Paste at the caret. Each attachment becomes an owned marker span via
    /// `attach_image`, so literal marker text never claims a payload.
    pub fn insert(self, app: &mut App) {
        let notice = self.notice();
        let mut attachments = self.attachments.into_iter();
        for (index, part) in self.parts.into_iter().enumerate() {
            if index > 0 {
                insert_input_text(app, " ");
            }
            match part {
                Some(path) => insert_input_text(app, &path),
                None => {
                    if let Some((media_type, data)) = attachments.next() {
                        attach_image(app, media_type, data);
                    }
                }
            }
        }
        app.set_status_notice(notice);
    }
}

pub(in crate::tui::app) fn handle_paste(app: &mut App, text: String) {
    app.rewind_ui.last_empty_escape = None;
    // An open question dialog owns the keyboard, and so its paste.
    if let Some(dialog) = app.dialog.as_mut().filter(|dialog| dialog.is_ask_user()) {
        dialog.paste_ask_user(&text);
        return;
    }
    if app
        .dialog
        .as_mut()
        .is_some_and(|dialog| dialog.paste_plugin_source(&text))
    {
        return;
    }
    if app.paste_account_manager_prompt(&text) {
        return;
    }
    if app.append_ssh_login_input(&text) {
        return;
    }
    paste_guard::note_paste();
    if crate::tui::is_ssh_remote() {
        // Paths belong to the remote machine, not the client's filesystem.
        handle_text_paste(app, text);
        app.set_status_notice("SSH paste: text only. File paths refer to the remote host; paste image bytes from the clipboard to attach an image.");
        return;
    }
    // Bracketed paste delivers text. Clipboard images use explicit shortcuts.
    if let Some(drop) = DroppedFiles::parse(&text, app.pending_images.len()) {
        drop.insert(app);
    } else if let Some(url) = super::super::extract_image_url(&text) {
        crate::logging::info(&format!("Downloading image from pasted URL: {}", url));
        app.set_status_notice("Downloading image...");
        let session_id = active_clipboard_session_id(app);
        spawn_blocking_or_thread(move || {
            let content = download_image_url_content(&url).unwrap_or_else(|| {
                ClipboardPasteContent::Error("Failed to download image".to_string())
            });
            publish_clipboard_result(
                session_id,
                ClipboardPasteKind::ImageUrl {
                    fallback_text: Some(text),
                },
                content,
            );
        });
    } else {
        handle_text_paste(app, text);
    }
}

pub(in crate::tui::app) fn handle_text_paste(app: &mut App, text: String) {
    if app.pending_login.is_none()
        && app.input.trim().is_empty()
        && let Some(warning) = crate::provider_catalog::chat_key_warning(&text)
    {
        app.reject_chat_key(warning);
        return;
    }
    crate::logging::info(&format!(
        "Text paste: {} chars, {} lines",
        text.len(),
        text.lines().count()
    ));

    let line_count = text.lines().count().max(1);
    if line_count < 5 {
        insert_input_text(app, &text);
        return;
    }
    if app.input_selection().is_none() && expand_matching_paste(app, &text) {
        return;
    }

    let placeholder = paste_placeholder(&text);
    insert_input_text_with_undo(app, &placeholder, false, Some(text));
}
