// Purpose: Bind input checkpoints, rewind conversation history and restore the prior state on undo.
// Invariants: Clear stale provider state and transient observations when the active transcript changes.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_metrics.rs
// ├── crates/jcode-base/src/session_telemetry.rs
// ├── crates/jcode-session-types/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/runtime_recovery.rs
// ├── crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent_tests/concurrency.rs
// └── crates/jcode-app-core/src/agent_tests/rewind.rs
use super::*;

impl Agent {
    pub(super) fn reset_runtime_state_for_session_change(&mut self) {
        self.active_skill = None;
        self.last_upstream_provider = None;
        self.last_connection_type = None;
        self.last_status_detail = None;
        self.pending_alerts.clear();
        self.reset_tool_output_tracking();
        if let Ok(mut queue) = self.soft_interrupt_queue.lock() {
            queue.clear();
        }
        self.background_tool_signal.reset();
        self.graceful_shutdown.reset();
        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.last_usage = TokenUsage::default();
        self.locked_tools = None;
        self.mcp_late_register_resolved = false;
        self.rewind_undo_snapshot = None;
        self.preserve_compaction_on_provider_reset = false;
    }

    /// A rewind keeps the session id, so a restart would read the disk copies.
    /// `delivered`: what the transcript held before. The copy of such a message
    /// can still be there, and nothing would show that it ran.
    fn discard_queued_input(&self, delivered: Vec<String>) {
        let queued = self.soft_interrupt_queue.lock();
        let queued = std::mem::take(&mut *queued.unwrap_or_else(|error| error.into_inner()));
        let mut ids = delivered;
        ids.extend(queued.into_iter().filter_map(|message| message.client_id));
        ids.extend(self.take_undropped());
        self.forget_soft_interrupts(ids);
    }

    pub(super) fn checkpoint_user_input(
        &mut self,
        prompt: &str,
        has_images: bool,
        synthetic: bool,
    ) -> Option<String> {
        if synthetic || !crate::session::is_authentic_user_input(prompt, has_images) {
            return None;
        }
        // The file snapshot is optional: a failed one (for example an
        // interrupted mutation that conflicts with an external edit) must not
        // block the prompt, which is still saved to the transcript.
        match self.session.create_rewind_checkpoint(prompt) {
            Ok(checkpoint) => Some(checkpoint.id),
            Err(error) => {
                logging::warn(&format!("Rewind checkpoint capture failed: {error:#}"));
                None
            }
        }
    }

    pub(super) fn bind_user_checkpoint(&mut self, checkpoint_id: Option<String>) -> Result<()> {
        if let Some(checkpoint_id) = checkpoint_id {
            let input_id = self
                .session
                .messages
                .last()
                .expect("user input was appended")
                .id
                .clone();
            if let Err(error) = self
                .session
                .bind_rewind_checkpoint(&checkpoint_id, &input_id)
            {
                logging::warn(&format!("Rewind checkpoint binding failed: {error:#}"));
            }
        }
        Ok(())
    }

    pub fn rewind_checkpoints(&self) -> Result<Vec<jcode_session_types::RewindCheckpoint>, String> {
        self.session.rewind_checkpoints()
    }

    pub async fn rewind_checkpoint(
        &mut self,
        checkpoint_id: &str,
        mode: jcode_session_types::RewindMode,
    ) -> Result<jcode_session_types::RewindResult, String> {
        let previous_len = self.session.messages.len();
        let delivered = self.delivered_ids();
        let undo = (mode == jcode_session_types::RewindMode::ConversationOnly
            && checkpoint_id.starts_with("assistant:"))
        .then(|| self.capture_rewind_undo_snapshot());
        let result = self.session.rewind_checkpoint(checkpoint_id, mode).await;
        if mode.restores_conversation() && self.session.messages.len() < previous_len {
            self.provider_session_id = None;
            self.discard_queued_input(delivered);
            self.reset_runtime_state_for_session_change();
            // The broad reset clears the old slot. Assistant rewind only changes
            // the transcript, so its retained sidecar metadata can support undo.
            self.rewind_undo_snapshot = undo;
            // Mark this before awaiting: errors or cancellation must prevent a
            // later turn from resuming the provider's discarded branch.
            self.provider_conversation_reset_pending = true;
            let provider_reset = self.ensure_provider_conversation_reset().await;
            if let Err(error) = provider_reset {
                return Err(match result {
                    Ok(_) => format!("Conversation rewound, but provider reset failed: {error:#}"),
                    Err(original) => format!("{original}; provider reset failed: {error:#}"),
                });
            }
        }
        result
    }

    fn capture_rewind_undo_snapshot(&self) -> RewindUndoSnapshot {
        RewindUndoSnapshot {
            messages: self.session.messages.clone(),
            visible_message_count: self.session.rewind_target_count(),
        }
    }

    pub(crate) async fn ensure_provider_conversation_reset(&mut self) -> Result<()> {
        if self.provider_conversation_reset_pending {
            // This is part of the retry gate: cancellation while waiting for a
            // compaction reader must not expose a summary of discarded history.
            if !self.preserve_compaction_on_provider_reset {
                let compaction = self.registry.compaction();
                let mut manager = compaction.write().await;
                manager.reset();
                manager.set_budget(self.provider.input_token_limit());
                manager.seed_restored_stored_messages_with(&self.session.messages);
            }
            // The session owns transcript replacement. Clear and fork bind
            // another id, rewind and undo invalidate proof in save_rewind.
            // A deferred account or profile reset replaces only the CLI.
            self.provider.reset_native_session().await?;
            self.provider_conversation_reset_pending = false;
            self.preserve_compaction_on_provider_reset = false;
        }
        Ok(())
    }

    pub(crate) fn has_unread_input(id: &str) -> Result<bool> {
        Ok(Session::claude_unread_path(id)?.try_exists()?)
    }

    /// The launch failed before a write and the turn has already unwound.
    /// No later prompt may treat the abandoned batch as fresh after restart.
    pub(crate) fn stop_unread_input(&mut self) -> Result<()> {
        if Self::has_unread_input(&self.session.id)? {
            self.session.commit_input_boundary()?;
        }
        Ok(())
    }

    /// Clear conversation history
    pub fn clear(&mut self) {
        let preserve_canary = self.session.is_canary;
        let preserve_testing_build = self.session.testing_build.clone();
        let preserve_debug = self.session.is_debug;
        let preserve_working_dir = self.session.working_dir.clone();

        self.session.mark_closed();
        self.finish_concurrency_tracking();
        self.persist_session_best_effort("pre-clear session close state");

        let mut new_session = Session::create(None, None);
        // begin_concurrency_tracking below writes the presence markers.
        new_session.mark_active_unregistered();
        new_session.model = Some(self.provider_model());
        new_session.provider_key = self.provider_key_for_new_session();
        new_session.capture_route(self.provider.as_ref());
        new_session.is_canary = preserve_canary;
        new_session.testing_build = preserve_testing_build;
        new_session.is_debug = preserve_debug;
        new_session.working_dir = preserve_working_dir;
        // A cleared worker stays narrowed when its new session is resumed later.
        new_session.tool_restriction = self.session.tool_restriction.clone();
        new_session.ensure_initial_session_context_message();

        new_session.tool_allowlist = self.session.tool_allowlist.clone();
        new_session.fence_execution_copy();
        self.execution_lock = None;
        self.session = new_session;
        self.provider.set_session_id(&self.session.id);
        self.begin_concurrency_tracking();
        self._tool_policy_registration = crate::tool::register_session_tool_policy(
            &self.session.id,
            self.allowed_tools.clone(),
            self.disabled_tools.clone(),
        );
        crate::tool::install_creation_ceiling(
            &self.session.id,
            self.session.tool_allowlist.as_deref(),
        );
        self.refresh_agents_md_snapshot();
        self.reconcile_explicit_provider_pin_route();
        self.reset_runtime_state_for_session_change();
        self.provider_session_id = None;
        self.seed_compaction_from_session();
        self.provider_conversation_reset_pending = true;
    }

    /// Clear provider session so the next turn sends full context.
    pub fn reset_provider_session(&mut self) {
        self.provider_session_id = None;
        self.session.provider_session_id = None;
        self.provider_conversation_reset_pending = true;
        self.persist_session_best_effort("provider session reset");
    }

    /// Change the model with `change`, on every path that has one. The provider
    /// starts over, unless the same Claude Code account serves the session
    /// before and after: its runtime takes a new model in place, or resumes the
    /// session with it, and its process can hold a follow-up not shown yet.
    pub(crate) fn change_model(
        &mut self,
        change: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let account = |agent: &Self| {
            let kind = crate::provider::AccountProviderKind::ClaudeCode;
            let label = || agent.provider.resolved_account_label(kind);
            agent.on_claude_code().then(label).flatten()
        };
        let before = account(self);
        change(self)?;
        if before.is_none() || before != account(self) {
            self.reset_provider_session();
        }
        Ok(())
    }

    /// Rewind the conversation to a 1-based visible transcript message index.
    ///
    /// The index is interpreted against the same rendered transcript the TUI
    /// numbers in `/rewind` (user/assistant entries only, tool cards and
    /// system notices excluded). Mapping through raw stored messages instead
    /// would count tool-result messages the UI never numbers, sending
    /// `/rewind N` far earlier than the on-screen message N (issue #432).
    ///
    /// Provider-side resumable sessions are reset so the next request sends the
    /// truncated context from scratch instead of continuing from a stale upstream
    /// conversation.
    pub fn rewind_to_message(&mut self, message_index: usize) -> Result<usize, String> {
        let message_count = self.session.rewind_target_count();
        let stored_len = self
            .session
            .rewind_stored_len_for_message(message_index)
            .ok_or_else(|| {
                format!(
                    "Invalid message number: {}. Valid range: 1-{}",
                    message_index, message_count
                )
            })?;

        let removed = message_count - message_index;
        self.invalidate_rewind_observation()?;
        let previous_len = self.session.messages.len();
        let delivered = self.delivered_ids();
        let undo = self.capture_rewind_undo_snapshot();
        let result = self.session.rewind_conversation_to_len(stored_len);
        if self.session.messages.len() < previous_len {
            self.provider_session_id = None;
            self.discard_queued_input(delivered);
            self.reset_runtime_state_for_session_change();
            self.reset_after_rewind();
            self.rewind_undo_snapshot = Some(undo);
            self.provider_conversation_reset_pending = true;
        }
        result.map_err(|error| format!("{error:#}"))?;
        Ok(removed)
    }

    pub fn undo_rewind(&mut self) -> Result<usize, String> {
        let Some(snapshot) = self.rewind_undo_snapshot.clone() else {
            return Err("No rewind to undo.".to_string());
        };
        if let Err(error) = self.invalidate_rewind_observation() {
            self.rewind_undo_snapshot = Some(snapshot);
            return Err(error);
        }

        let current_count = self.session.rewind_target_count();
        let restored = snapshot.visible_message_count.saturating_sub(current_count);
        let delivered = self.delivered_ids();
        let previous_ids: Vec<_> = self.session.messages.iter().map(|m| m.id.clone()).collect();
        let result = self.session.restore_rewind_messages(snapshot.messages);
        let changed = !self
            .session
            .messages
            .iter()
            .map(|m| &m.id)
            .eq(previous_ids.iter());
        if result.is_ok() || changed {
            // Never resume the old provider branch, even when undo restores its
            // transcript. Reset also consumes the one-slot in-memory snapshot.
            self.provider_session_id = None;
            self.discard_queued_input(delivered);
            self.reset_runtime_state_for_session_change();
            self.reset_after_rewind();
            self.provider_conversation_reset_pending = true;
        }
        result.map_err(|error| format!("{error:#}"))?;
        Ok(restored)
    }

    // A synchronous rewind must not block the runtime or silently retain a
    // prompt from the old transcript. Fail before modifying history or undo.
    fn invalidate_rewind_observation(&self) -> Result<(), String> {
        let compaction = self.registry.compaction();
        let mut manager = compaction
            .try_write()
            .map_err(|_| "Compaction is busy. Retry the rewind when it finishes.".to_string())?;
        manager.clear_observed_input_tokens();
        Ok(())
    }

    fn reset_after_rewind(&mut self) {
        crate::session_telemetry::clear_context(&self.session.id);
        crate::session_metrics::invalidate_context(&self.session.id);
        self.last_usage = TokenUsage {
            pricing: Some(crate::protocol::UsagePricingStatus::Partial),
            ..Default::default()
        };
        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.locked_tools = None;
        self.reset_tool_output_tracking();
    }
}
