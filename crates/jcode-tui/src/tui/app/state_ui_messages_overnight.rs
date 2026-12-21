// Purpose: Refresh an overnight progress card and append newly persisted session rows.
// Invariants: Throttle refreshes and limit transcript tailing to the current session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_messages_overnight.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-overnight-core/src/model.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── external: serde_json [runtime]
use super::*;
use crate::overnight::OvernightRunStatus;
const OVERNIGHT_CARD_REFRESH_INTERVAL: Duration = Duration::from_secs(5);

impl App {
    pub(in crate::tui::app) fn upsert_overnight_display_card(
        &mut self,
        manifest: &crate::overnight::OvernightManifest,
    ) -> bool {
        let Ok(content) = crate::overnight::format_progress_card_content(manifest) else {
            return false;
        };
        let title = Some("Overnight".to_string());
        let idx = self.display_messages.iter().rposition(|message| {
            message.role == "overnight"
                && serde_json::from_str::<crate::overnight::OvernightProgressCard>(&message.content)
                    .is_ok_and(|card| card.run_id == manifest.run_id)
        });
        if let Some(idx) = idx {
            self.replace_display_message_title_and_content(idx, title, content)
        } else {
            self.push_display_message(DisplayMessage::overnight(content));
            true
        }
    }

    pub(in crate::tui::app) fn maybe_refresh_overnight_display_card(&mut self) -> bool {
        if crate::tui::is_ssh_remote() {
            return false;
        }
        let now = Instant::now();
        if self
            .last_overnight_card_refresh
            .is_some_and(|last| now.duration_since(last) < OVERNIGHT_CARD_REFRESH_INTERVAL)
        {
            return false;
        }
        self.last_overnight_card_refresh = Some(now);

        let has_card = self
            .display_messages
            .iter()
            .any(|message| message.role == "overnight");
        let Ok(Some(manifest)) = crate::overnight::latest_manifest() else {
            return false;
        };
        let active = matches!(
            manifest.status,
            OvernightRunStatus::Running | OvernightRunStatus::CancelRequested
        );
        if !has_card && !active {
            return false;
        }
        let card_changed = self.upsert_overnight_display_card(&manifest);
        let transcript_changed = self.maybe_tail_overnight_current_session_transcript(&manifest);
        card_changed || transcript_changed
    }

    fn maybe_tail_overnight_current_session_transcript(
        &mut self,
        manifest: &crate::overnight::OvernightManifest,
    ) -> bool {
        if manifest.coordinator_session_id != self.session.id {
            return false;
        }
        let Ok(latest_session) = crate::session::Session::load(&self.session.id) else {
            return false;
        };
        if latest_session.messages.len() <= self.session.messages.len() {
            return false;
        }

        let appended: Vec<DisplayMessage> = latest_session.messages[self.session.messages.len()..]
            .iter()
            .filter_map(display_message_from_stored_message)
            .collect();
        self.session = latest_session;
        self.restore_local_usage();
        if appended.is_empty() {
            return false;
        }
        for message in appended {
            self.push_display_message(message);
        }
        true
    }
}
