// Purpose: Compose and update one status card for each maintenance action.
// Invariants: Match both title and row type and invalidate the transcript when editing or removing a card.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_maintenance_cards.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/state_ui_maintenance_cards.rs
// └── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
use super::*;

impl App {
    pub(super) fn client_maintenance_busy_message(
        current: crate::bus::ClientMaintenanceAction,
        requested: crate::bus::ClientMaintenanceAction,
    ) -> String {
        if current == requested {
            format!("{} already running in the background.", current.title())
        } else {
            format!(
                "{} already running in the background. Wait for it to finish before starting {}.",
                current.title(),
                requested.noun()
            )
        }
    }

    fn client_maintenance_card_title(action: crate::bus::ClientMaintenanceAction) -> String {
        action.title().to_string()
    }

    pub(super) fn client_maintenance_card_message(
        action: crate::bus::ClientMaintenanceAction,
        status: impl Into<String>,
        note: impl Into<String>,
    ) -> String {
        let note = note.into();
        let mut content = format!("Status: {}", status.into());
        if !note.is_empty() {
            content.push_str("\n\n");
            content.push_str(&note);
        }
        if action == crate::bus::ClientMaintenanceAction::Rebuild {
            content.push_str(
                "\n\nPipeline: git pull --ff-only → cargo build --release → cargo test --release -- --test-threads=1",
            );
        }
        content
    }

    pub(super) fn set_client_maintenance_message(
        &mut self,
        action: crate::bus::ClientMaintenanceAction,
        content: String,
    ) {
        let title = Self::client_maintenance_card_title(action);
        if let Some(idx) = self
            .display_messages
            .iter()
            .rposition(|message| Self::is_client_maintenance_message(message, &title))
        {
            let message = &mut self.display_messages[idx];
            let title_changed = message.title.as_deref() != Some(title.as_str());
            if title_changed {
                message.title = Some(title);
            }
            if message.content != content || title_changed {
                message.content = content;
                self.bump_display_messages_version();
            }
        } else {
            self.push_display_message(DisplayMessage::system(content).with_title(title));
        }
    }

    pub(super) fn remove_client_maintenance_message(
        &mut self,
        action: crate::bus::ClientMaintenanceAction,
    ) -> bool {
        let title = Self::client_maintenance_card_title(action);
        let Some(idx) = self
            .display_messages
            .iter()
            .rposition(|message| Self::is_client_maintenance_message(message, &title))
        else {
            return false;
        };
        self.display_messages.remove(idx);
        self.bump_display_messages_version();
        true
    }
}
