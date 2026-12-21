// Purpose: Seed compaction from the stored session, track injected memories, persist session state best-effort and apply OpenAI native compaction to provider messages.
// Invariants: Session compaction state mirrors the manager after every change, and persistence failures are logged rather than aborting the turn.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// └── crates/jcode-base/src/session.rs
use super::*;

impl Agent {
    pub(super) fn seed_compaction_from_session(&mut self) {
        logging::info(&format!(
            "seed_compaction_from_session: session has {} messages",
            self.session.messages.len()
        ));
        let compaction = self.registry.compaction();
        let mut manager = match compaction.try_write() {
            Ok(manager) => manager,
            Err(_) => {
                logging::warn(
                    "seed_compaction_from_session: compaction lock unavailable, skipping restore",
                );
                return;
            }
        };
        manager.reset();
        manager.set_context_cap_override(self.session.context_cap);
        let budget = self.provider.input_token_limit();
        manager.set_budget_for_provider(budget, self.provider.name());
        if let Some(state) = self.session.compaction.as_ref() {
            manager.restore_persisted_stored_state_with(state, &self.session.messages);
        } else {
            manager.seed_restored_stored_messages_with(&self.session.messages);
        }
        let sanitized_state = if manager.discard_oversized_openai_native_compaction() {
            Some(manager.persisted_state())
        } else {
            None
        };
        logging::info(&format!(
            "seed_compaction_from_session: seeded compaction with {} messages",
            self.session.messages.len()
        ));
        drop(manager);
        if let Some(state) = sanitized_state {
            self.session.compaction = state.map(Arc::new);
            self.persist_session_best_effort("sanitized oversized OpenAI native compaction");
        }
    }

    pub(super) fn sync_memory_dedup_state_from_session(&self) {
        crate::memory::sync_injected_memories(
            &self.session.id,
            &self.session.injected_memory_ids(),
        );
    }

    pub(super) fn record_memory_injection_in_session(
        &mut self,
        memory: &crate::memory::PendingMemory,
    ) {
        let count = memory.count.max(1);
        let age_ms = memory.computed_at.elapsed().as_millis() as u64;
        let summary = if count == 1 {
            "🧠 auto-recalled 1 memory".to_string()
        } else {
            format!("🧠 auto-recalled {} memories", count)
        };
        let display_prompt = memory.display_prompt.clone().unwrap_or_else(|| {
            if memory.prompt.trim().is_empty() {
                "# Memory\n\n## Notes\n1. (empty injection payload)".to_string()
            } else {
                memory.prompt.clone()
            }
        });

        self.session.record_memory_injection(
            summary,
            display_prompt,
            count as u32,
            age_ms,
            memory.memory_ids.clone(),
        );
        if let Err(err) = self.session.save() {
            logging::warn(&format!(
                "Failed to persist memory injection for session {}: {}",
                self.session.id, err
            ));
        }
    }

    pub(super) fn memory_injection_message(memory: &crate::memory::PendingMemory) -> Message {
        Message::user(&format!(
            "<system-reminder>\n{}\n</system-reminder>",
            memory.prompt
        ))
    }

    pub(crate) fn prepare_memory_injection_message(
        &mut self,
        memory: &crate::memory::PendingMemory,
    ) -> (Message, bool) {
        let message = Self::memory_injection_message(memory);
        let persist = crate::config::config().features.persist_memory_injections;
        if persist {
            self.add_message_with_display_role(
                Role::User,
                message.content.clone(),
                Some(StoredDisplayRole::System),
            );
            self.persist_session_best_effort("persisted memory injection message");
        }
        (message, persist)
    }

    pub(super) fn persist_session_best_effort(&mut self, context: &str) {
        if let Err(err) = self.session.save() {
            logging::warn(&format!(
                "Failed to persist {} for session {}: {}",
                context, self.session.id, err
            ));
        }
    }

    /// Persist a user's explicit choice even before the first message, so a
    /// `/server-reload` resumes this session on it instead of a fresh one.
    pub(super) fn persist_user_choice_best_effort(&mut self, context: &str) {
        if let Err(err) = self.session.save_prepared() {
            logging::warn(&format!(
                "Failed to persist {} for session {}: {}",
                context, self.session.id, err
            ));
        }
    }

    pub(super) fn sync_session_compaction_state_from_manager(
        &mut self,
        manager: &crate::compaction::CompactionManager,
    ) {
        if !manager.persisted_state_matches(self.session.compaction.as_deref()) {
            self.session.compaction = manager.persisted_state().map(Arc::new);
            if let Err(err) = self.session.save() {
                logging::error(&format!(
                    "Failed to persist compaction state for session {}: {}",
                    self.session.id, err
                ));
            }
        }
    }

    pub(super) fn apply_openai_native_compaction(
        &mut self,
        encrypted_content: String,
        compacted_count: usize,
    ) -> Result<(Option<u64>, Option<u64>)> {
        // Measure the context before and after so clients can show what the
        // compaction did. OpenAI does not report these sizes for native
        // compaction, so jcode's own estimate is the best available figure.
        let compaction = self.registry.compaction();
        let pre_tokens = match compaction.try_read() {
            Ok(manager) => {
                Some(manager.token_estimate_with(self.session.provider_messages()) as u64)
            }
            Err(_) => None,
        };
        let encrypted_content_len = encrypted_content.len();
        let (summary_text, openai_encrypted_content) =
            if crate::provider::openai_request::openai_encrypted_content_is_sendable(
                &encrypted_content,
            ) {
                (String::new(), Some(encrypted_content))
            } else {
                logging::warn(&format!(
                    "Discarding oversized OpenAI native compaction payload before persist ({} chars)",
                    encrypted_content_len,
                ));
                (
                    crate::provider::openai_request::openai_encrypted_content_fallback_summary(
                        encrypted_content_len,
                    ),
                    None,
                )
            };
        let state = crate::session::StoredCompactionState {
            summary_text,
            openai_encrypted_content: openai_encrypted_content.map(Into::into),
            covers_up_to_turn: compacted_count,
            original_turn_count: compacted_count,
            compacted_count,
        };

        self.session.compaction = Some(Arc::new(state.clone()));
        let mut post_tokens = None;
        if let Ok(mut manager) = compaction.try_write() {
            manager
                .set_budget_for_provider(self.provider.input_token_limit(), self.provider.name());
            manager.restore_persisted_stored_state_with(&state, &self.session.messages);
            post_tokens =
                Some(manager.token_estimate_with(self.session.provider_messages()) as u64);
        }

        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.locked_tools = None;
        self.mcp_late_register_resolved = false;
        self.provider_session_id = None;
        self.session.provider_session_id = None;
        self.session.save()?;
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "native_compaction_applied",
                "provider_native_compaction_persisted",
            )
            .with_session_id(self.session.id.clone())
            .force_attribution(),
        );
        Ok((pre_tokens, post_tokens))
    }

    pub(super) fn messages_for_provider(&mut self) -> (Vec<Message>, Option<CompactionEvent>) {
        if self.provider.supports_compaction() || self.session.compaction.is_some() {
            let compaction = self.registry.compaction();
            match compaction.try_write() {
                Ok(mut manager) => {
                    manager.set_budget(self.provider.input_token_limit());
                    let discarded_oversized_native =
                        manager.discard_oversized_openai_native_compaction();
                    let messages = {
                        let all_messages = self.session.provider_messages();
                        if self.provider.uses_jcode_compaction() {
                            let action =
                                manager.ensure_context_fits(all_messages, self.provider.clone());
                            match action {
                                crate::compaction::CompactionAction::BackgroundStarted {
                                    trigger,
                                } => {
                                    logging::info(&format!(
                                        "Background compaction started ({})",
                                        trigger
                                    ));
                                }
                                crate::compaction::CompactionAction::HardCompacted(dropped) => {
                                    logging::warn(&format!(
                                        "Emergency hard compact: dropped {} messages (context was critical)",
                                        dropped
                                    ));
                                }
                                crate::compaction::CompactionAction::None => {}
                            }
                        }
                        manager.messages_for_api_with(all_messages)
                    };
                    let event = manager.take_compaction_event();
                    if event.is_some() || discarded_oversized_native {
                        self.sync_session_compaction_state_from_manager(&manager);
                    }
                    if event.is_some() {
                        self.note_compaction_applied();
                        self.persist_session_best_effort("compaction completion");
                    }
                    let user_count = messages
                        .iter()
                        .filter(|message| matches!(message.role, Role::User))
                        .count();
                    let assistant_count = messages.len().saturating_sub(user_count);
                    logging::info(&format!(
                        "messages_for_provider (compaction): returning {} messages (user={}, assistant={})",
                        messages.len(),
                        user_count,
                        assistant_count,
                    ));
                    return (messages, event);
                }
                Err(_) => {
                    logging::info("messages_for_provider: compaction lock failed, using session");
                }
            };
        }

        let all_messages = self.session.provider_messages();
        let mut messages = all_messages.to_vec();
        crate::compaction::compact_request_images(&mut messages);
        let user_count = messages
            .iter()
            .filter(|message| matches!(message.role, Role::User))
            .count();
        let assistant_count = messages.len().saturating_sub(user_count);
        logging::info(&format!(
            "messages_for_provider (session): returning {} messages (user={}, assistant={})",
            messages.len(),
            user_count,
            assistant_count,
        ));
        (messages, None)
    }
}
