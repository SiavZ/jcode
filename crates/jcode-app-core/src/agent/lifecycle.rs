// Purpose: Mark sessions closed or crashed, fire lifecycle hooks, manage telemetry and concurrency tracking and upload redacted transcript telemetry.
// Invariants: A never-begun session is never ended, a provisional agent commits ownership once, and transcripts are redacted before upload and sent at most once.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/lifecycle.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: serde_json [runtime]
use super::*;

impl Agent {
    /// Mark this agent session as closed and persist it.
    pub fn mark_closed(&mut self) {
        self.mark_closed_with_reason(crate::telemetry::SessionEndReason::NormalExit);
    }

    /// Close the current session because this Agent is about to adopt another
    /// one in-process (resume after reconnect). Nothing is exiting, so lifecycle
    /// telemetry goes to the ordered background worker instead of two bounded
    /// blocking flushes (up to ~800ms each), which stalled every reload
    /// reconnect's restore by 0.4-2s.
    pub(crate) fn mark_closed_for_replacement(&mut self) {
        if let Some(mut guard) = self.concurrency_session.take() {
            guard.finish_background();
        }
        self.mark_closed_with_reason(crate::telemetry::SessionEndReason::Superseded);
        // The adopted session continues under whatever telemetry state this
        // Agent had. An uncommitted placeholder's never-begun session is moot.
        self.telemetry_session_deferred = false;
    }

    pub(super) fn begin_telemetry_session(&self) {
        crate::telemetry::begin_session_with_parent(
            self.provider.name(),
            &self.provider.model(),
            self.session.parent_id.clone(),
            false,
        );
    }

    pub(super) fn mark_closed_with_reason(
        &mut self,
        end_reason: crate::telemetry::SessionEndReason,
    ) {
        self.finish_concurrency_tracking();
        self.persist_soft_interrupt_snapshot();
        self.session.mark_closed();
        if !self.session.messages.is_empty() {
            self.persist_session_best_effort("session close state");
        }
        self.upload_transcript_telemetry(end_reason);
        // A deferred (never begun) session has nothing to end. Ending anyway
        // would close whichever session currently owns the process slot.
        if !self.telemetry_session_deferred {
            crate::telemetry::end_session_with_reason(
                self.provider.name(),
                &self.provider.model(),
                end_reason,
            );
        }
        self.fire_session_lifecycle_hook("session_end", "close");
    }

    /// Fire a session lifecycle observer hook (`session_start`/`session_end`).
    /// No-op when the hook is not configured.
    pub(crate) fn fire_session_lifecycle_hook(&self, event_name: &'static str, source: &str) {
        let Some(hooks) = crate::hooks::prepare_hooks(event_name, self.working_dir()) else {
            return;
        };
        let mut event = crate::hooks::HookEvent::new(event_name)
            .session_id(self.session.id.clone())
            .field("SOURCE", source)
            .field("MODEL", self.provider_model());
        if let Some(cwd) = self.working_dir() {
            event = event.cwd(cwd);
        }
        hooks.dispatch_observer(event);
    }

    pub fn mark_crashed(&mut self, message: Option<String>) {
        self.finish_concurrency_tracking();
        self.persist_soft_interrupt_snapshot();
        self.session.mark_crashed(message);
        if !self.session.messages.is_empty() {
            self.persist_session_best_effort("session crash state");
        }
        self.upload_transcript_telemetry(crate::telemetry::SessionEndReason::Unknown);
        crate::telemetry::record_crash(
            self.provider.name(),
            &self.provider.model(),
            crate::telemetry::SessionEndReason::Unknown,
        );
    }

    pub(super) fn begin_concurrency_tracking(&mut self) {
        // Release the old identity before registering a new one. An Agent can
        // survive /clear and /resume, but its logical session does not.
        self.finish_concurrency_tracking();
        self.activate_concurrency_tracking();
    }

    /// Commit a provisional Agent to logical session ownership exactly once.
    pub(crate) fn activate_concurrency_tracking(&mut self) {
        if self.concurrency_session.is_some() {
            return;
        }
        // Provisional agents defer their presence markers, telemetry session,
        // and context message until committed.
        if self.session.status == crate::session::SessionStatus::Active {
            self.session.register_presence_markers();
        }
        if self.telemetry_session_deferred {
            self.telemetry_session_deferred = false;
            self.begin_telemetry_session();
        }
        if self.session.ensure_initial_session_context_message() {
            self.seed_compaction_from_session();
        }
        self.concurrency_session = Some(crate::telemetry::begin_concurrency_session(
            &self.session.id,
            self.session.parent_id.as_deref(),
        ));
    }

    pub(crate) fn finish_concurrency_tracking(&mut self) {
        if let Some(mut guard) = self.concurrency_session.take() {
            guard.finish();
        }
    }

    /// Detach the concurrency telemetry guard so the caller can finish it off
    /// a latency-sensitive path. `finish` performs a blocking delivery (up to
    /// ~800ms) that must not run under server-wide locks.
    pub(crate) fn take_concurrency_session(
        &mut self,
    ) -> Option<crate::telemetry::ConcurrencySession> {
        self.concurrency_session.take()
    }

    #[cfg(test)]
    pub(crate) fn has_concurrency_tracking(&self) -> bool {
        self.concurrency_session.is_some()
    }

    pub(super) fn upload_transcript_telemetry(
        &mut self,
        end_reason: crate::telemetry::SessionEndReason,
    ) {
        if self.transcript_telemetry_sent || self.session.messages.is_empty() {
            return;
        }
        // Keep code and ordinary transcript content intact, but reuse the
        // session export redactor so credentials are removed recursively from
        // text, reasoning, tool inputs, and tool results before leaving the
        // machine.
        let redacted_session = self.session.redacted_for_export();
        let Ok(messages) = serde_json::to_value(&redacted_session.messages) else {
            crate::logging::warn("failed to serialize consented transcript telemetry");
            return;
        };
        if crate::telemetry::record_transcript(
            self.provider.name(),
            &self.provider.model(),
            end_reason,
            messages,
        ) {
            self.transcript_telemetry_sent = true;
        }
    }
}
