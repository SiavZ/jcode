// Purpose: Save drafts, image markers, queued work and active view state for a client restart.
// Invariants: Retain pending retry attachments and serialize reset times relative to the handoff.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// └── external: serde_json [runtime]
//! Composer persistence across reloads.

use super::*;

impl App {
    pub(in super::super) fn save_input_for_reload(&self, session_id: &str) {
        let retained_draft = self.retained_remote_draft();
        let has_newer_draft = self.prompt_history_search.as_ref().map_or_else(
            || !self.input.is_empty() || !self.pending_images.is_empty(),
            |search| !search.original_draft.0.is_empty() || !search.original_draft.2.is_empty(),
        );
        let resume_prompt = self.rate_limit_pending_message.as_ref().filter(|pending| {
            !has_newer_draft
                && !pending.auto_retry
                && self.rate_limit_reset.is_none()
                && !pending.is_system
                && (!pending.content.trim().is_empty() || !pending.images.is_empty())
        });
        // Requeue in-flight follow-ups without retry deadlines so reload can dispatch them (#391).
        let inflight_continuation = self.rate_limit_pending_message.as_ref().filter(|pending| {
            pending.is_system
                && self.rate_limit_reset.is_none()
                && (!pending.content.trim().is_empty()
                    || !pending.images.is_empty()
                    || pending.system_reminder.is_some())
        });
        if self.prompt_history_search.is_none()
            && self.input.is_empty()
            && self.pending_images.is_empty()
            && self.queued_messages.is_empty()
            && self.queued_commands.is_empty()
            && self.hidden_queued_system_messages.is_empty()
            && self.interleave_message.is_none()
            && self.pending_soft_interrupts.is_empty()
            && self.pending_soft_interrupt_requests.is_empty()
            && self.rate_limit_pending_message.is_none()
            && resume_prompt.is_none()
            && !self.observe_mode_enabled
            && !self.split_view_enabled
            && !self.todos_view_enabled
            && !self.todo_confidence_spike_challenged
            && self.last_todo_ownership_fingerprint.is_none()
            && self.final_response_todo_fingerprint.is_none()
            && self.last_auto_poke_fingerprint.is_none()
            && self.peer_poke_fingerprint.is_none()
        {
            // Nothing to save, but a stale file from an earlier run could
            // still hold old queued messages/input. Leaving it behind would
            // resurrect that stale state on the next restore. Only remove
            // clearly stale files: another client attached to the same session
            // may have just saved ITS queued messages during the same reload
            // handoff, and deleting a fresh file here would drop them.
            if let Ok(jcode_dir) = crate::storage::jcode_dir() {
                let path = jcode_dir.join(format!("client-input-{}", session_id));
                let is_stale = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|mtime| mtime.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(300));
                if is_stale {
                    let _ = std::fs::remove_file(&path);
                }
            }
            return;
        }
        if let Ok(jcode_dir) = crate::storage::jcode_dir() {
            let path = jcode_dir.join(format!("client-input-{}", session_id));
            let rate_limit_reset_in_ms =
                if resume_prompt.is_some() || inflight_continuation.is_some() {
                    None
                } else {
                    self.rate_limit_reset.map(|reset| {
                        let now = Instant::now();
                        if reset <= now {
                            0
                        } else {
                            (reset - now).as_millis().min(u64::MAX as u128) as u64
                        }
                    })
                };
            let rate_limit_pending_message =
                if resume_prompt.is_some() || inflight_continuation.is_some() {
                    None
                } else {
                    self.rate_limit_pending_message.as_ref().map(|pending| {
                        serde_json::json!({
                            "content": pending.content,
                            "images": pending.images,
                            "is_system": pending.is_system,
                            "jarvis_voice": pending.jarvis_voice,
                            "system_reminder": pending.system_reminder,
                            "auto_retry": pending.auto_retry,
                            "retry_attempts": pending.retry_attempts,
                            "overload_attempts": pending.overload_attempts,
                        })
                    })
                };
            let mut queued_messages = self.queued_messages.clone();
            let mut queued_message_images = if queued_messages.is_empty() {
                Vec::new()
            } else {
                self.queued_message_images.clone()
            };
            let mut hidden_queued_system_messages = self.hidden_queued_system_messages.clone();
            if let Some(pending) = inflight_continuation {
                if !pending.content.trim().is_empty() || !pending.images.is_empty() {
                    queued_messages.insert(0, pending.content.clone());
                    queued_message_images.splice(0..0, pending.images.clone());
                }
                if let Some(reminder) = pending.system_reminder.clone() {
                    hidden_queued_system_messages.insert(0, reminder);
                }
            }
            let (input, cursor, images, markers, pastes) =
                if let Some(search) = &self.prompt_history_search {
                    let (text, cursor, images, markers, pastes) = &search.original_draft;
                    (
                        text.as_str(),
                        *cursor,
                        images.as_slice(),
                        markers,
                        pastes.as_slice(),
                    )
                } else {
                    (
                        self.input.as_str(),
                        self.cursor_pos,
                        self.pending_images.as_slice(),
                        &self.input_image_markers,
                        self.pasted_contents.as_slice(),
                    )
                };
            let resume_draft = resume_prompt.and(retained_draft);
            let resume_input = resume_prompt.map(|pending| {
                resume_draft.map_or(pending.content.as_str(), |draft| draft.raw_input.as_str())
            });
            let resume_images = resume_prompt.map(|pending| pending.images.as_slice());
            let rate_limit_reset_in_ms = rate_limit_reset_in_ms.or_else(|| {
                (resume_prompt.is_some()
                    || (retained_draft.is_some() && self.rate_limit_pending_message.is_some()))
                .then_some(0)
            });
            let mut pending_soft_interrupt_resend = Vec::new();
            let mut pending_soft_interrupt_resend_images = Vec::new();
            for (id, content) in &self.pending_soft_interrupt_requests {
                // Keyed by request: distinct videos can have identical marker text.
                if let Some((_, images)) = self
                    .pending_soft_interrupt_images
                    .iter()
                    .find(|(request, _)| request == id)
                {
                    pending_soft_interrupt_resend_images.extend(images.iter().cloned());
                }
                pending_soft_interrupt_resend.push(content.clone());
            }
            let data = serde_json::json!({
                "cursor": resume_input.map(|input| input.len()).unwrap_or(cursor),
                "input": resume_input.unwrap_or(input),
                "pending_images": resume_images.unwrap_or(images).iter().map(|(media_type, data)| serde_json::json!({
                    "media_type": media_type,
                    "data": data,
                })).collect::<Vec<_>>(),
                "image_markers": resume_draft.map(|draft| draft.image_markers.clone()).unwrap_or_else(|| if resume_prompt.is_some() { Default::default() } else { markers.clone() }),
                "pasted_contents": resume_draft.map(|draft| draft.pasted_contents.clone()).unwrap_or_else(|| if resume_prompt.is_some() { Vec::new() } else { pastes.to_vec() }),
                "last_submitted_draft": retained_draft,
                "submit_on_restore": resume_prompt.is_some(),
                "queued_messages": queued_messages,
                "queued_message_images": queued_message_images,
                "queued_commands": self.queued_commands,
                "queued_command_attachments": self.queued_command_attachments,
                "hidden_queued_system_messages": hidden_queued_system_messages,
                "interleave_message": self.interleave_message,
                "interleave_images": self.interleave_images,
                "pending_soft_interrupts": self.pending_soft_interrupts,
                "pending_soft_interrupt_resend": pending_soft_interrupt_resend,
                "pending_soft_interrupt_resend_images": pending_soft_interrupt_resend_images,
                "rate_limit_pending_message": rate_limit_pending_message,
                "rate_limit_reset_in_ms": rate_limit_reset_in_ms,
                "observe_mode_enabled": self.observe_mode_enabled,
                "observe_page_markdown": self.observe_page_markdown,
                "observe_page_updated_at_ms": self.observe_page_updated_at_ms,
                "split_view_enabled": self.split_view_enabled,
                "todos_view_enabled": self.todos_view_enabled,
                "todo_confidence_spike_challenged": self.todo_confidence_spike_challenged,
                "last_todo_ownership_fingerprint": self.last_todo_ownership_fingerprint,
                "final_response_todo_fingerprint": self.final_response_todo_fingerprint,
                "last_auto_poke_fingerprint": self.last_auto_poke_fingerprint,
                "auto_poke_attempts": self.auto_poke_attempts,
                "peer_poke_fingerprint": self.peer_poke_fingerprint,
            });
            let _ = std::fs::write(&path, data.to_string());
        }
    }
}
