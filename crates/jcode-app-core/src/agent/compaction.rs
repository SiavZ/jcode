// Purpose: Coordinate relay checkpoints, manual compaction, completion events and context accounting.
// Invariants: Invalidate stale prompt state after compaction and distinguish token overflow from payload size failures.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction_context_limit_tests.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/session_commands/mod.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/kv_cache_monitor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction_context_limit_tests.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/runtime_recovery.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use super::*;
use crate::compaction::LocalCompactionReason;

mod image_recovery;
mod recovery;
impl Agent {
    pub(crate) async fn gateway_continuation_history(&mut self) -> Vec<Message> {
        let compaction = self.registry.compaction();
        let mut manager = compaction.write().await;
        manager.messages_for_continuation_with(self.session.provider_messages())
    }

    /// Flush an idle session before optional process replacement. Never abandon
    /// a pending compaction or lose a completed summary that has not been polled.
    pub(crate) fn checkpoint_idle_runtime_upgrade(&mut self) -> Result<()> {
        self.poll_compaction_completion_event();
        let compaction = self.registry.compaction();
        let manager = compaction
            .try_read()
            .map_err(|_| anyhow::anyhow!("compaction state is busy"))?;
        anyhow::ensure!(!manager.is_compacting(), "compaction is still running");
        self.session.compaction = manager.persisted_state().map(Arc::new);
        // Prepared blank sessions also have externally visible IDs. Ordinary
        // save intentionally skips these until the first user message.
        self.session.save_prepared()?;
        let mut pending = self
            .soft_interrupt_queue
            .try_lock()
            .map_err(|_| anyhow::anyhow!("queued input is busy or poisoned"))?;
        crate::soft_interrupt_store::snapshot(self.session_id(), &mut pending)?;
        Ok(())
    }

    pub(super) fn note_compaction_applied(&mut self) {
        self.cache_tracker.reset();
        self.kv_cache_monitor.reset();
        self.locked_tools = None;
        self.provider_session_id = None;
        self.session.provider_session_id = None;
    }

    pub fn poll_compaction_completion_event(&mut self) -> Option<CompactionEvent> {
        let provider_messages = self.session.messages_for_provider();
        let compaction = self.registry.compaction();
        let event = match compaction.try_write() {
            Ok(mut manager) => {
                let event = manager.poll_compaction_event_with(&provider_messages);
                if event.is_some() {
                    self.sync_session_compaction_state_from_manager(&manager);
                }
                event
            }
            Err(_) => return None,
        };

        if event.is_some() {
            self.note_compaction_applied();
            self.persist_session_best_effort("compaction completion");
        }

        event
    }

    // A relay summary request would execute another hosted agent turn. Use
    // the same thresholds, but build a synchronous local checkpoint instead.
    pub(super) fn preflight_relay_context(&mut self) {
        let compaction = self.registry.compaction();
        let reason = {
            let Ok(manager) = compaction.try_read() else {
                return;
            };
            let history = self.session.provider_messages();
            if manager.hard_context_usage_with(history) >= crate::compaction::CRITICAL_THRESHOLD {
                LocalCompactionReason::Critical
            } else if manager.should_compact_with(history) {
                LocalCompactionReason::Threshold
            } else {
                return;
            }
        };
        let (notice, _) = self.checkpoint_relay(reason);
        logging::info(&format!("Serverless checkpoint (threshold): {notice}"));
    }

    // The gateway may have executed tools before rejecting the next inference.
    // Prepare the next continuation, never replay the failed turn here.
    pub(super) fn checkpoint_relay_error(&mut self, message: &str) {
        if self.provider.name() == "serverless"
            && crate::network_retry::hosted_turn_stop(message).is_none()
            && Self::is_context_limit_error(message)
        {
            let (notice, _) = self.checkpoint_relay(LocalCompactionReason::ContextOverflow);
            logging::info(&format!(
                "Serverless checkpoint (context rejection): {notice}"
            ));
        }
    }

    // A summary request through this relay would start another real agent turn.
    fn checkpoint_relay(&mut self, reason: LocalCompactionReason) -> (String, bool) {
        let compaction = self.registry.compaction();
        let Ok(mut manager) = compaction.try_write() else {
            return ("Compaction is busy. Try again shortly.".into(), false);
        };
        let dropped = match manager.compact_locally_with(self.session.provider_messages(), reason) {
            Ok(count) => count,
            Err(reason) => return (format!("Cannot compact: {reason}"), false),
        };
        self.sync_session_compaction_state_from_manager(&manager);
        drop(manager);
        self.note_compaction_applied();
        self.persist_session_best_effort("serverless checkpoint");
        (
            format!("Compacted {dropped} earlier messages locally. Full transcript retained."),
            true,
        )
    }

    /// Manual `/compact [focus]` through the typed compaction service, as the
    /// daemon's text for `CompactResult`. `trusted` names the daemon authority
    /// and the caller that asked.
    pub fn request_manual_compaction(
        &mut self,
        focus: Option<String>,
        trusted: &crate::session_commands::MetadataAuthorityContext<'_>,
    ) -> (String, bool) {
        use crate::protocol::command::CommandOutcome;
        use crate::session_commands::{self as service, CompactIntent};
        if self.provider.name() == "serverless" {
            return self.checkpoint_relay(LocalCompactionReason::Manual);
        }
        let session_id = self.session_id().to_string();
        let intent = CompactIntent::Run { focus };
        let invocation = service::compact_invocation(&session_id, &intent, trusted);
        let outcome = service::execute_compact(
            &session_id,
            &self.registry.compaction(),
            self.provider.fork(),
            &self.session.messages_for_provider(),
            &invocation,
            trusted,
        );
        let status = |budget: &serde_json::Value| {
            format!(
                "**Context Status:**\n{}",
                service::compact_status_lines(budget)
            )
        };
        match outcome {
            CommandOutcome::Completed { data, .. } => (
                format!(
                    "{}\n\n📦 **Compacting context** (manual) — summarizing older messages in the background to stay within the context window.\n\
                    The summary will be applied automatically when ready.",
                    status(&data["budget"])
                ),
                true,
            ),
            CommandOutcome::Unsupported { error }
            | CommandOutcome::Rejected { error }
            | CommandOutcome::Conflict { error }
            | CommandOutcome::Failed { error } => match &error.detail {
                Some(detail) => (
                    format!(
                        "{}\n\n⚠ **Cannot compact:** {}",
                        status(&detail["budget"]),
                        detail["reason"].as_str().unwrap_or("unknown reason")
                    ),
                    false,
                ),
                None => (service::compact_notice(&error.message_key), false),
            },
            other => (format!("Compaction was not started: {other:?}"), false),
        }
    }

    fn is_context_limit_error(error: &str) -> bool {
        crate::compaction::is_context_limit_error(error)
    }

    /// The caller resolves the context with the same transport convention
    /// used by token reports, before the active route can change.
    pub(super) async fn update_compaction_usage_from_stream(&self, observed: Option<u64>) {
        let compaction = self.registry.compaction();
        let mut manager = compaction.write().await;
        if let Some(observed) = observed
            && (self.provider.uses_jcode_compaction() || self.provider.name() == "serverless")
        {
            manager.update_observed_input_tokens(observed);
            if observed > 0 {
                manager.push_token_snapshot(observed);
            }
        } else {
            manager.clear_observed_input_tokens();
        }
    }

    /// Push an embedding snapshot for the semantic compaction mode.
    /// Called after each assistant turn with a short text snippet.
    /// No-op if the embedding model is unavailable or mode is not semantic.
    pub(super) fn push_embedding_snapshot_if_semantic(&mut self, text: &str) {
        use crate::config::CompactionMode;
        let is_semantic = {
            let compaction = self.registry.compaction();
            compaction
                .try_read()
                .map(|m| m.mode() == CompactionMode::Semantic)
                .unwrap_or(false)
        };
        if !is_semantic {
            return;
        }
        let compaction = self.registry.compaction();
        if let Ok(mut manager) = compaction.try_write() {
            manager.push_embedding_snapshot(text);
        };
    }
}

#[cfg(test)]
#[path = "compaction_context_limit_tests.rs"]
mod context_limit_tests;

#[cfg(test)]
mod image_recovery_tests;
