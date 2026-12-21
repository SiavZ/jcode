// Purpose: Route incoming user prompts and swarm notices to the owning session and journal.
// Invariants: Validate the owner before recording and keep inactive prompts out of the visible transcript.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_writer.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/auto_poke_cycles.rs
// └── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
//! Keep peer prompt display and recall bound to their captured session owner.
use super::*;
use crate::tui::DisplayMessage;

impl App {
    pub(in crate::tui::app) fn handle_peer_user_message(
        &mut self,
        session_id: Option<&str>,
        content: &str,
    ) {
        let text = content.trim();
        if text.is_empty() {
            return;
        }
        let Some(owner) = session_id.filter(|owner| {
            !owner.is_empty()
                && *owner != ".."
                && !owner.contains(['/', '\\'])
                && !owner.chars().any(char::is_control)
        }) else {
            // Legacy frames cannot prove ownership, even for later backfill.
            if session_id.is_none() {
                self.set_status_notice(
                    "Peer prompts need a newer server. Update Jcode on the server and reconnect.",
                );
            }
            return;
        };
        let visible = self.peer_prompt_owner_is_visible(owner);
        if !super::super::commands::is_poke_message(text) {
            if let Some(swarm) =
                super::super::remote_notifications::swarm_delivery_display_message(text)
            {
                if visible {
                    self.push_display_message(swarm);
                }
                return;
            }
            self.record_peer_prompt_history(owner, text);
            if visible {
                self.push_display_message(DisplayMessage::user(text.to_string()));
            } else if self.prompt_history_scope.switch_pending
                && self.remote_session_id.as_deref() == Some(owner)
                && self.prompt_history_scope.display_session_id.as_deref() == Some(owner)
                && owner.len().saturating_add(text.len()) <= MAX_PERSISTED_BYTES
            {
                // A failed switch keeps this source transcript; successful History replaces it.
                let pending = &mut self.prompt_history_scope.pending_peer_messages;
                pending.push((owner.to_string(), text.to_string()));
                while pending.len() > MAX_PERSISTED_PROMPTS
                    || pending
                        .iter()
                        .map(|(owner, text)| owner.len() + text.len())
                        .sum::<usize>()
                        > MAX_PERSISTED_BYTES
                {
                    drop(pending.remove(0));
                }
            }
            return;
        }
        if !visible {
            return;
        }
        self.start_poke_request();
        let notice = crate::todo::auto_poke_display_summary(text)
            .map(str::to_string)
            .unwrap_or_else(|| {
                let count = text
                    .strip_prefix("You have ")
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|n| match n.parse::<usize>() {
                        Ok(count) => Some(count),
                        Err(error) => {
                            crate::logging::debug(&format!(
                                "Peer poke summary has no numeric count: {error}"
                            ));
                            None
                        }
                    });
                match count {
                    Some(count) => format!(
                        "👉 {} incomplete todo{}. We poked it for you. /poke off to stop.",
                        count,
                        if count == 1 { "" } else { "s" },
                    ),
                    None => text.to_string(),
                }
            });
        self.push_display_message(DisplayMessage::system(notice));
        // Drop an identical continuation this window queued but has not sent.
        let before = self.queued_messages.len();
        self.queued_messages.retain(|queued| queued.trim() != text);
        if self.queued_messages.len() != before && !self.has_queued_followups() {
            self.pending_queued_dispatch = false;
        }
        if let Some(fingerprint) = self.current_incomplete_poke_fingerprint()
            && text.starts_with("You have ")
        {
            // A peer owns continuation for this unchanged state. Do not send
            // competing retries from every attached window.
            self.last_auto_poke_fingerprint = Some(fingerprint.clone());
            self.auto_poke_attempts = crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS;
            self.peer_poke_fingerprint = Some(fingerprint);
        }
    }

    pub(in crate::tui::app) fn peer_prompt_owner_is_visible(&self, owner: &str) -> bool {
        !self.prompt_history_scope.switch_pending
            && self.remote_session_id.as_deref() == Some(owner)
            && self.prompt_history_scope.display_session_id.as_deref() == Some(owner)
    }

    pub(in crate::tui::app) fn record_peer_prompt_history(&mut self, owner: &str, text: &str) {
        let Some(text) = self.recordable_prompt(text) else {
            return;
        };
        let already_most_recent = if self.prompt_history_scope.session_id.as_deref() == Some(owner)
        {
            if self.peer_prompt_owner_is_visible(owner) {
                self.capture_visible_prompt_history();
            }
            let Some(history) = self.persisted_prompt_history.as_mut() else {
                return;
            };
            let already_most_recent = history.last().is_some_and(|last| last == text);
            history.retain(|entry| entry != text);
            history.push(text.to_string());
            cap_history(history);
            already_most_recent
        } else {
            // Cold disk journals load through the writer, including queued jobs.
            // SSH attachments retain the existing bounded memory cache instead.
            match self.prompt_history_scope.sessions.remove(owner) {
                Some((mut history, revision)) => {
                    history.retain(|entry| entry != text);
                    history.push(text.to_string());
                    cap_history(&mut history);
                    self.cache_prompt_history(owner.to_string(), history, revision);
                }
                None if self.prompt_history_path(owner).is_none() => {
                    let mut history = vec![text.to_string()];
                    cap_history(&mut history);
                    self.cache_prompt_history(owner.to_string(), history, 0);
                }
                None => {}
            }
            false
        };
        if !already_most_recent && let Some(path) = self.prompt_history_path(owner) {
            self.prompt_history_scope
                .writer
                .enqueue(PromptHistoryWrite::Submission(path, text.to_string()));
        }
    }
}
