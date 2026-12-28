// Purpose: Append, replace, trim and classify stored messages and aggregate token usage.
// Invariants: Invalidate derived history on full edits, preserve existing titles and apply image budgets to canonical content.
// Outbound module/file tree:
// crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/memory_profile.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/profile.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/bounded_wire_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/clone_policy_tests.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests/resume.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/metadata_tests.rs
// ├── crates/jcode-base/src/session/persistence.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/prewarm.rs
// ├── crates/jcode-base/src/session/reload_handoff.rs
// ├── crates/jcode-base/src/session/render/final_text_tests.rs
// ├── crates/jcode-base/src/session/render/image_context_tests.rs
// ├── crates/jcode-base/src/session/render/prompt_count_tests.rs
// ├── crates/jcode-base/src/session/rewind.rs
// ├── crates/jcode-base/src/session/transcript.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-base/src/session_tests/cases/history_window.rs
// ├── crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/rewind.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/session_tests/cases/startup.rs
// ├── crates/jcode-base/src/session_tests/cases_additional_tests.rs
// ├── crates/jcode-base/src/session_tests/compaction_elision.rs
// ├── crates/jcode-base/src/session_tests/export_redaction.rs
// ├── crates/jcode-base/src/session_tests/export_sharing.rs
// ├── crates/jcode-base/src/session_tests/memory_profile_tests.rs
// ├── crates/jcode-base/src/session_tests/reasoning_render_tests.rs
// ├── crates/jcode-base/src/session_tests/shared_compaction.rs
// ├── crates/jcode-base/src/session_tests/shared_payload.rs
// ├── crates/jcode-base/src/session_tests/tool_image_decay.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
use super::*;

impl Session {
    /// Finish every user fork with both the inherited transcript and its independent plan.
    pub fn save_fork(&mut self, parent_id: &str, parent_name: &str) -> anyhow::Result<()> {
        self.append_fork_notice(parent_id, parent_name);
        self.save()?;
        crate::todo::copy_fork_todo_state(parent_id, &self.id)
    }

    /// Append a model-visible notice telling the agent this session is a fork
    /// of `parent_session_id`'s conversation.
    ///
    /// Forking happens when the user splits a window mid-conversation (often
    /// while the parent agent is still streaming) and points the new window at
    /// a clone of the transcript. Without this notice the forked agent assumes
    /// it owns the in-flight request, duplicating the parent's work. The
    /// notice is wrapped in `<system-reminder>` so it stays out of the visible
    /// transcript while still reaching the model on the next turn.
    pub(crate) fn append_fork_notice(
        &mut self,
        parent_session_id: &str,
        parent_display_name: &str,
    ) {
        let text = format!(
            "<system-reminder>\nThis session was forked (split) from session {parent} ({parent_id}) by the user. \
The full conversation above is inherited from that session, but the original agent in {parent} \
is still active and will continue handling whatever request or work was in progress there. \
Do NOT continue or duplicate that in-flight work here. Treat the next user message as a fresh \
request in this new forked session, using the inherited conversation only as context.\n</system-reminder>",
            parent = parent_display_name,
            parent_id = parent_session_id,
        );
        self.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
            Some(StoredDisplayRole::System),
        );
        self.retain_as_context();
    }

    pub fn add_message(
        &mut self,
        role: Role,
        content: impl Into<crate::message::SharedContent>,
    ) -> String {
        self.add_message_ext_with_display_role(role, content, None, None, None)
    }

    pub fn add_message_with_duration(
        &mut self,
        role: Role,
        content: impl Into<crate::message::SharedContent>,
        tool_duration_ms: Option<u64>,
    ) -> String {
        self.add_message_ext_with_display_role(role, content, tool_duration_ms, None, None)
    }

    pub fn add_message_with_display_role(
        &mut self,
        role: Role,
        content: impl Into<crate::message::SharedContent>,
        display_role: Option<StoredDisplayRole>,
    ) -> String {
        self.add_message_ext_with_display_role(role, content, None, None, display_role)
    }

    pub fn add_message_ext(
        &mut self,
        role: Role,
        content: impl Into<crate::message::SharedContent>,
        tool_duration_ms: Option<u64>,
        token_usage: Option<StoredTokenUsage>,
    ) -> String {
        self.add_message_ext_with_display_role(role, content, tool_duration_ms, token_usage, None)
    }

    pub fn add_message_ext_with_display_role(
        &mut self,
        role: Role,
        content: impl Into<crate::message::SharedContent>,
        tool_duration_ms: Option<u64>,
        token_usage: Option<StoredTokenUsage>,
        display_role: Option<StoredDisplayRole>,
    ) -> String {
        let id = new_id("message");
        self.append_stored_message(StoredMessage {
            id: id.clone(),
            role,
            content: content.into(),
            display_role,
            timestamp: Some(Utc::now()),
            tool_duration_ms,
            token_usage,
        });
        id
    }

    pub fn append_stored_message(&mut self, message: StoredMessage) {
        self.memory_profile_cache.messages_count += 1;
        self.memory_profile_cache.messages_json_bytes += stored_message_json_bytes(&message);
        self.memory_profile_cache
            .message_stats
            .merge_from(&summarize_blocks(&message.content));
        self.adopt_prompt_title(&message);
        let adds_tool_image = message_has_tool_image(&message.content);
        self.messages.push(message);
        self.mark_messages_append_dirty();
        if adds_tool_image {
            self.decay_old_tool_images();
        }
    }

    /// Replace inline screenshots from older tool results with short text
    /// markers once they exceed the tool image budget, so computer-use and
    /// browser sessions do not grow the transcript without bound (#1680). The
    /// newest screenshots keep their data and are still sent to the provider.
    /// Returns the number of images replaced.
    pub fn decay_old_tool_images(&mut self) -> usize {
        let mut contents: Vec<_> = self.messages.iter_mut().map(|m| &mut m.content).collect();
        let stripped = jcode_compaction_core::decay_old_tool_images_in_contents(&mut contents);
        if stripped > 0 {
            self.mark_memory_profile_dirty();
            self.mark_messages_full_dirty();
        }
        stripped
    }

    /// Name an untitled session after its first real user prompt so lists show
    /// something recognizable instead of a generic placeholder. Renames,
    /// bookmark labels, and todo goals still take precedence at display time.
    fn adopt_prompt_title(&mut self, message: &StoredMessage) {
        if self.title.is_some()
            || message.role != Role::User
            || !is_visible_conversation_message(message)
        {
            return;
        }
        self.title = message.content.iter().find_map(|block| match block {
            ContentBlock::Text { text, .. } => prompt_title(text),
            _ => None,
        });
    }

    /// Give sessions recorded before prompt titles existed the same fallback.
    pub(crate) fn backfill_prompt_title(&mut self) {
        if self.title.is_some() {
            return;
        }
        let first_prompt = self
            .messages
            .iter()
            .find(|message| message.role == Role::User && is_visible_conversation_message(message))
            .cloned();
        if let Some(message) = first_prompt {
            self.adopt_prompt_title(&message);
        }
    }

    pub fn insert_message(&mut self, index: usize, message: StoredMessage) {
        self.messages.insert(index, message);
        self.mark_memory_profile_dirty();
        self.mark_messages_full_dirty();
    }

    pub fn replace_messages(&mut self, messages: Vec<StoredMessage>) {
        self.messages = messages;
        self.mark_memory_profile_dirty();
        self.mark_messages_full_dirty();
    }

    /// Copy the live transcript into a child, not the parent's rewind-only gaps.
    pub fn inherit_history(&mut self, parent: &Self) {
        self.replace_messages(parent.messages.clone());
        self.compaction = parent.compaction.clone();
        self.omitted_response_after.clear();
        if !parent.omitted_response_after.is_empty() {
            for msg in &parent.messages {
                if parent.has_omitted_response_after(&msg.id) {
                    self.omitted_response_after.insert(msg.id.clone());
                }
            }
        }
    }

    /// Recovery assigns a fresh ID, so move the gap with the surviving row.
    pub fn add_recovered_message(&mut self, source: &Self, msg: StoredMessage) {
        let id = self.add_message_ext(msg.role, msg.content, msg.tool_duration_ms, msg.token_usage);
        if source.has_omitted_response_after(&msg.id) {
            self.omitted_response_after.insert(id);
        }
    }

    pub fn truncate_messages(&mut self, len: usize) {
        if len < self.messages.len() {
            self.messages.truncate(len);
            self.mark_memory_profile_dirty();
            // What no file holds yet needs no new snapshot to go away, and a
            // full disk has no room for one.
            let unsaved = len >= self.persist_state.messages_len;
            let mode = self.persist_state.messages_mode;
            self.mark_messages_full_dirty();
            if unsaved {
                self.persist_state.messages_mode = mode;
            }
        }
    }

    /// Drop oversized inline images from the stored transcript, oldest-first,
    /// until the total remaining base64 image payload fits within
    /// `target_total_chars`. Used to recover from provider HTTP 413
    /// "request too large" errors, which are driven by base64 image payload size
    /// rather than the token context window.
    ///
    /// Mutates and persists the authoritative transcript (replacing each dropped
    /// image with a short text marker) and invalidates the provider-message
    /// cache so the next API call reflects the reduced payload. Returns the
    /// number of images that were stripped.
    pub fn strip_oversized_images(&mut self, target_total_chars: usize) -> usize {
        let mut contents: Vec<_> = self.messages.iter_mut().map(|m| &mut m.content).collect();
        let stripped = jcode_compaction_core::strip_large_images_in_contents(
            &mut contents,
            target_total_chars,
        );
        if stripped > 0 {
            self.mark_memory_profile_dirty();
            self.mark_messages_full_dirty();
        }
        stripped
    }

    pub fn visible_conversation_message_count(&self) -> usize {
        self.messages
            .iter()
            .filter(|message| is_visible_conversation_message(message))
            .count()
    }

    pub fn visible_conversation_messages(&self) -> Vec<&StoredMessage> {
        self.messages
            .iter()
            .filter(|message| is_visible_conversation_message(message))
            .collect()
    }

    pub fn stored_len_for_visible_conversation_message(
        &self,
        visible_index: usize,
    ) -> Option<usize> {
        if visible_index == 0 {
            return None;
        }

        let mut count = 0usize;
        for (stored_index, message) in self.messages.iter().enumerate() {
            if is_visible_conversation_message(message) {
                count += 1;
                if count == visible_index {
                    return Some(stored_index + 1);
                }
            }
        }
        None
    }

    /// Replace every stored inline image with a text note, after a provider
    /// deterministically rejected an image (#1712). Persisted on next save.
    pub fn strip_all_images(&mut self) -> usize {
        let mut contents: Vec<_> = self.messages.iter_mut().map(|m| &mut m.content).collect();
        let stripped = jcode_compaction_core::strip_all_images_in_contents(&mut contents);
        if stripped > 0 {
            self.mark_memory_profile_dirty();
            self.mark_messages_full_dirty();
        }
        stripped
    }

    /// Remove all ToolUse content blocks from a specific message.
    /// Used when tool calls are discarded (e.g. due to truncated output / max_tokens).
    pub fn remove_tool_use_blocks(&mut self, message_id: &str) {
        for msg in &mut self.messages {
            if msg.id == *message_id {
                msg.content
                    .retain(|block| !matches!(block, ContentBlock::ToolUse { .. }));
                self.mark_memory_profile_dirty();
                self.mark_messages_full_dirty();
                break;
            }
        }
    }
}
