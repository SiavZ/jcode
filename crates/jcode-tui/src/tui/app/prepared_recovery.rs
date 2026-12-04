//! Purpose: retain the complete consumed composer across remote holds and recovery.
use super::*;

impl App {
    pub(super) fn restore_complete_prepared_draft(&mut self, draft: input::PreparedInput) {
        self.cancel_prompt_history_search();
        let newer = self.take_input_draft();
        remote::restore_prepared_remote_input(self, draft);
        if !newer.0.is_empty() || !newer.2.is_empty() {
            self.remember_input_undo_state();
            self.restore_input_draft(newer);
            self.push_display_message(DisplayMessage::system(
                "Previous prompt saved · Ctrl+Z to restore",
            ));
        }
        self.reset_tab_completion();
        self.sync_model_picker_preview_from_input();
    }

    pub(super) fn retained_remote_draft(&self) -> Option<&input::PreparedInput> {
        self.last_submitted_draft
            .as_ref()
            .filter(|(id, draft)| {
                *id == self.current_message_id
                    && self
                        .rate_limit_pending_message
                        .as_ref()
                        .is_some_and(|pending| {
                            !pending.is_system
                                && draft.expanded == pending.content
                                && draft.images == pending.images
                        })
            })
            .map(|(_, draft)| draft)
    }

    pub(super) fn restore_retained_remote_draft(&mut self) -> bool {
        if self.retained_remote_draft().is_none() {
            return false;
        }
        if let Some((_, draft)) = self.last_submitted_draft.take() {
            self.restore_complete_prepared_draft(draft);
        }
        true
    }

    pub(super) fn hold_current_remote_request(&mut self) {
        self.last_submitted_draft = self
            .last_submitted_draft
            .take()
            .filter(|(id, draft)| {
                *id == self.current_message_id
                    && self
                        .rate_limit_pending_message
                        .as_ref()
                        .is_some_and(|pending| {
                            !pending.is_system
                                && draft.expanded == pending.content
                                && draft.images == pending.images
                        })
            })
            .map(|(_, draft)| (None, draft));
        self.current_message_id = None;
    }

    pub(super) fn restore_remote_replay_skill(&mut self) -> bool {
        let Some((id, draft)) = self.last_submitted_draft.as_ref() else {
            return true;
        };
        let matches_payload = if let Some(pending) = self.rate_limit_pending_message.as_ref() {
            !pending.is_system
                && draft.expanded == pending.content
                && draft.images == pending.images
        } else {
            self.submit_input_on_startup
                && draft.raw_input == self.input
                && draft.images == self.pending_images
                && draft.image_markers == self.input_image_markers
                && draft.pasted_contents == self.pasted_contents
        };
        if *id != self.current_message_id || !matches_payload {
            return true;
        }
        let expanded_raw = draft.expanded_raw_input();
        if expanded_raw == draft.expanded {
            self.active_skill = None;
            return true;
        }
        let snapshot = self.current_skills_snapshot();
        let skill = snapshot
            .resolve_invocation(draft.routing_input())
            .filter(|routing| {
                snapshot.get(routing.name).is_some()
                    && routing.prompt_from_input(&expanded_raw) == Some(draft.expanded.as_str())
            })
            .map(|routing| routing.name.to_string());
        if let Some(skill) = skill {
            self.active_skill = Some(skill);
            return true;
        }
        if self.rate_limit_pending_message.is_some()
            && let Some((_, draft)) = self.last_submitted_draft.take()
        {
            self.restore_complete_prepared_draft(draft);
        }
        self.clear_pending_remote_retry();
        self.last_submitted_input = None;
        self.submit_input_on_startup = false;
        self.set_status_notice("Restored skill prompt needs review; its original skill or payload no longer matches the available skills");
        false
    }

    pub(super) fn decode_reload_pastes(value: &serde_json::Value) -> Vec<String> {
        let Some(saved) = value.get("pasted_contents") else {
            return Vec::new();
        };
        match serde_json::from_value(saved.clone()) {
            Ok(pastes) => pastes,
            Err(_) => {
                crate::logging::warn("Invalid saved paste metadata; ignored");
                Vec::new()
            }
        }
    }

    pub(super) fn decode_retained_draft(value: &serde_json::Value) -> Option<input::PreparedInput> {
        let saved = value.get("last_submitted_draft")?.clone();
        if saved.is_null() {
            return None;
        }
        match serde_json::from_value(saved) {
            Ok(draft) => Some(draft),
            Err(_) => {
                crate::logging::warn("Invalid saved prompt metadata; ignored");
                None
            }
        }
    }
}
