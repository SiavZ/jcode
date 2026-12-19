// Purpose: Handle /save, /unsave and /rename by persisting session bookmark and title metadata and refreshing the session list.
// Invariants: A failed persist reports the error and stops before cache invalidation, while checkpoint maintenance warnings are shown without undoing the change.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/metadata.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// └── crates/jcode-tui/src/tui/session_picker.rs
use super::*;

pub(super) fn handle_metadata_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed == "/save" || trimmed.starts_with("/save ") {
        let label = trimmed.strip_prefix("/save").unwrap_or("").trim();
        let label = if label.is_empty() {
            None
        } else {
            Some(label.to_string())
        };
        match app.session.set_saved_persisted(true, label.clone()) {
            Ok(outcome) => {
                if let Some(warning) = outcome.maintenance_warning() {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Session bookmark applied, but checkpoint maintenance failed: {warning}"
                    )));
                }
            }
            Err(e) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to save session: {}",
                    e
                )));
                return true;
            }
        }
        crate::tui::session_picker::invalidate_session_list_cache();
        app.trigger_save_memory_extraction();
        let name = app.session.display_name().to_string();
        let msg = if let Some(ref lbl) = app.session.save_label {
            format!(
                "📌 Session {} saved as \"{}\". It will appear at the top of /resume.",
                name, lbl,
            )
        } else {
            format!(
                "📌 Session {} saved. It will appear at the top of /resume.",
                name,
            )
        };
        app.push_display_message(DisplayMessage::system(msg));
        app.set_status_notice("Session saved");
        return true;
    }

    if trimmed == "/unsave" {
        match app.session.set_saved_persisted(false, None) {
            Ok(outcome) => {
                if let Some(warning) = outcome.maintenance_warning() {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Bookmark removal applied, but checkpoint maintenance failed: {warning}"
                    )));
                }
            }
            Err(e) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to save session: {}",
                    e
                )));
                return true;
            }
        }
        crate::tui::session_picker::invalidate_session_list_cache();
        let name = app.session.display_name().to_string();
        app.push_display_message(DisplayMessage::system(format!(
            "Removed bookmark from session {}.",
            name,
        )));
        app.set_status_notice("Bookmark removed");
        return true;
    }

    if trimmed == "/rename" || trimmed.starts_with("/rename ") {
        let title = trimmed.strip_prefix("/rename").unwrap_or("").trim();
        if title.is_empty() {
            app.push_display_message(DisplayMessage::error(
                "Usage: /rename <session name> or /rename --clear".to_string(),
            ));
            return true;
        }

        if title == "--clear" {
            match app.session.rename_title_persisted(None, None) {
                Ok(outcome) => {
                    if let Some(warning) = outcome.maintenance_warning() {
                        app.push_display_message(DisplayMessage::system(format!(
                            "Session name cleared, but checkpoint maintenance failed: {warning}"
                        )));
                    }
                }
                Err(e) => {
                    app.push_display_message(DisplayMessage::error(format!(
                        "Failed to clear session name: {}",
                        e
                    )));
                    return true;
                }
            }
            crate::tui::session_picker::invalidate_session_list_cache();
            app.update_terminal_title();
            let name = app.session.display_title_or_name().to_string();
            app.push_display_message(DisplayMessage::system(format!(
                "Cleared custom name. Session title is now {}.",
                name,
            )));
            app.set_status_notice("Session name cleared");
            return true;
        }

        match app
            .session
            .rename_title_persisted(Some(title.to_string()), None)
        {
            Ok(outcome) => {
                if let Some(warning) = outcome.maintenance_warning() {
                    app.push_display_message(DisplayMessage::system(format!(
                        "Session rename applied, but checkpoint maintenance failed: {warning}"
                    )));
                }
            }
            Err(e) => {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to rename session: {}",
                    e
                )));
                return true;
            }
        }
        crate::tui::session_picker::invalidate_session_list_cache();
        app.update_terminal_title();
        app.push_display_message(DisplayMessage::system(format!(
            "Renamed session to {}.",
            title,
        )));
        app.set_status_notice("Session renamed");
        return true;
    }
    false
}
