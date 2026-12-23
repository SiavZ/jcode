// Purpose: Apply paste completions and expose clipboard and bracketed paste actions.
// Invariants: Accept startup paste only for its originating client through first attach, reject stale sessions and preserve URL fallback text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// └── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard_paste_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_control_sequence_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/retained_contract_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// └── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_clipboard_paste_completed(
        &mut self,
        result: ClipboardPasteCompleted,
    ) -> bool {
        // An unassigned client has no server ID yet. Its private startup
        // target stays valid across the first attach, not a session switch.
        let startup = self.is_remote
            && self.accept_startup_pastes
            && result.session_id == self.remote_client_instance_id;
        if !startup && active_clipboard_session_id(self) != result.session_id {
            return false;
        }

        match result.content {
            ClipboardPasteContent::Image {
                media_type,
                base64_data,
            } => {
                attach_image(self, media_type, base64_data);
            }
            ClipboardPasteContent::Text(text) => {
                if matches!(&self.status_notice, Some((notice, _)) if notice == READING_CLIPBOARD) {
                    self.status_notice = None;
                }
                if let Some(drop) = DroppedFiles::parse(&text, self.pending_images.len()) {
                    drop.insert(self);
                } else {
                    handle_text_paste(self, text);
                }
            }
            ClipboardPasteContent::Empty => match result.kind {
                ClipboardPasteKind::Smart => {
                    self.set_status_notice("No text or image in clipboard");
                }
                ClipboardPasteKind::ImageOnly => self.set_status_notice("No image in clipboard"),
                ClipboardPasteKind::ImageUrl { fallback_text } => {
                    if let Some(text) = fallback_text {
                        handle_text_paste(self, text);
                    } else {
                        self.set_status_notice("Failed to download image");
                    }
                }
            },
            ClipboardPasteContent::Error(message) => {
                self.set_status_notice(message);
                if let ClipboardPasteKind::ImageUrl {
                    fallback_text: Some(text),
                } = result.kind
                {
                    handle_text_paste(self, text);
                }
            }
        }
        true
    }
}

impl App {
    /// Try to paste whatever is in the clipboard.
    /// Prefers text when available, otherwise falls back to image data.
    /// Used by Ctrl+V handlers in both local and remote mode.
    pub(in crate::tui::app) fn paste_from_clipboard(&mut self) {
        paste_from_clipboard(self);
    }

    /// Queue a message to be sent later
    /// Handle bracketed paste: store text content (image URLs are still detected inline)
    pub(in crate::tui::app) fn handle_paste(&mut self, text: String) {
        self.rewind_ui.last_empty_escape = None;
        self.wake_idle_hibernation();
        handle_paste(self, text);
    }
}
