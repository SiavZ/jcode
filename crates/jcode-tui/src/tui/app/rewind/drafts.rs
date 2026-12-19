// Purpose: Save queued prompts, commands and image attachments into composer undo state before clearing continuation work.
// Invariants: Filter automatic pokes and preserve each saved draft's image count.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-base/src/session/render/user_input.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// └── crates/jcode-tui/src/tui/app/state_ui_input_undo.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// └── crates/jcode-tui/src/tui/app/rewind/local.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn clear_rewind_continuation_state(&mut self) {
        self.preserve_rewind_queued_drafts();
        self.clear_pending_remote_retry();
        self.clear_pending_fallback_offer();
        self.last_submitted_input = None;
        self.pending_turn = false;
        self.pending_queued_dispatch = false;
        self.account_change_resend_at = None;
        self.local_usage_limit_resume_attempts = 0;
        self.submit_input_on_startup = false;
        self.compacted_history_lazy = Default::default();
        self.pending_history_anchor = None;
        self.pending_resize_anchor = None;
    }

    fn preserve_rewind_queued_drafts(&mut self) {
        let submitted = self
            .last_submitted_draft
            .take()
            .map(|(_, prepared)| prepared)
            .into_iter()
            .chain(self.pending_prompt_after_model_switch.take())
            .chain(self.pending_prompt_before_history.take())
            .filter(|prepared| {
                crate::session::is_authentic_user_input(
                    &prepared.expanded,
                    !prepared.images.is_empty(),
                )
            })
            .collect::<Vec<_>>();
        // Retry/fallback holds are not replayed after a restore; keep human
        // payloads that differ from the submitted draft as editable drafts.
        let mut held: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for (text, images, system) in [
            self.rate_limit_pending_message
                .as_ref()
                .map(|p| (&p.content, &p.images, p.is_system)),
            self.pending_fallback_resend
                .as_ref()
                .map(|p| (&p.content, &p.images, p.is_system)),
        ]
        .into_iter()
        .flatten()
        {
            if !system
                && !super::super::commands::is_poke_message(text)
                && submitted
                    .iter()
                    .all(|p| p.expanded != *text || p.images != *images)
                && !held.iter().any(|(t, i)| t == text && i == images)
            {
                held.push((text.clone(), images.clone()));
            }
        }
        let mut prompts = std::mem::take(&mut self.pending_soft_interrupts);
        self.pending_soft_interrupt_requests.clear();
        if let Some(prompt) = self.interleave_message.take() {
            prompts.push(prompt);
        }
        prompts.append(&mut self.queued_messages);
        prompts.retain(|prompt| !super::super::commands::is_poke_message(prompt));
        let mut images = std::mem::take(&mut self.interleave_images);
        images.append(&mut self.queued_message_images);
        let commands = std::mem::take(&mut self.queued_commands);
        if !prompts.is_empty()
            || !images.is_empty()
            || !commands.is_empty()
            || !submitted.is_empty()
            || !held.is_empty()
        {
            // Saving queued drafts must not normalize legacy image markers in
            // the live composer. Assistant restores leave that draft exact.
            self.input_typing_undo = None;
            let draft = self.input_draft_snapshot();
            self.save_rewind_draft(draft);
            for prepared in submitted {
                let cursor = prepared.raw_input.len();
                self.save_rewind_draft((
                    prepared.raw_input,
                    cursor,
                    std::sync::Arc::new(prepared.images),
                    prepared.image_markers,
                    std::sync::Arc::new(prepared.pasted_contents),
                ));
            }
            for (text, images) in held {
                self.save_rewind_queued_draft(text, images);
            }
            for command in commands {
                self.save_rewind_queued_draft(command, Vec::new());
            }
            if !prompts.is_empty() || !images.is_empty() {
                self.save_rewind_queued_draft(prompts.join("\n\n"), images);
            }
        }
        self.hidden_queued_system_messages.clear();
        self.remote_interrupt_ack_deadline = None;
        self.queued_followup_starved_since = None;
    }

    fn save_rewind_queued_draft(&mut self, text: String, images: Vec<(String, String)>) {
        self.save_rewind_draft(super::super::input_images::draft_for_payload(text, images));
    }

    fn save_rewind_draft(&mut self, draft: super::super::input_images::InputUndoSnapshot) {
        let image_count = draft.2.len();
        if self.input_undo_stack.last() == Some(&draft)
            && self.input_undo_image_counts.last() == Some(&image_count)
        {
            return;
        }
        self.push_input_undo_snapshot(draft);
        if let Some(count) = self.input_undo_image_counts.last_mut() {
            *count = image_count;
        }
    }
}
