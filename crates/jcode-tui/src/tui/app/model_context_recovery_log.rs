// Purpose: Describe retry state and pending work in structured recovery events.
// Invariants: Record counts and control flags without prompts, provider bodies or attachment bytes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/model_context_recovery_log.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/response_output.rs
use super::*;

impl App {
    /// Diagnostic metadata only. Never include prompts, reminders, credentials,
    /// provider error bodies, or image bytes in recovery event fields.
    pub(in crate::tui::app) fn recovery_log_fields(
        &self,
        reason: &str,
    ) -> Vec<(&'static str, String)> {
        let pending = self.rate_limit_pending_message.as_ref();
        vec![
            (
                "auto_resume_enabled",
                self.auto_poke_incomplete_todos.to_string(),
            ),
            (
                "has_final_response",
                self.streaming
                    .response_output
                    .has_final_response()
                    .to_string(),
            ),
            (
                "runtime_generation",
                self.remote_turn_fence
                    .diagnostic_identity()
                    .map(|turn| turn.runtime_generation.clone())
                    .unwrap_or_else(|| "none".into()),
            ),
            (
                "turn_id",
                self.remote_turn_fence
                    .diagnostic_identity()
                    .map(|turn| turn.turn_id.to_string())
                    .unwrap_or_else(|| "none".into()),
            ),
            (
                "retry_delay_ms",
                self.rate_limit_reset
                    .map(|deadline| {
                        deadline
                            .saturating_duration_since(Instant::now())
                            .as_millis()
                            .to_string()
                    })
                    .unwrap_or_else(|| "none".into()),
            ),
            ("reason", reason.to_string()),
            (
                "session_id",
                self.remote_session_id
                    .as_deref()
                    .unwrap_or(&self.session.id)
                    .to_string(),
            ),
            (
                "request_id",
                self.current_message_id
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| "none".into()),
            ),
            ("pending", pending.is_some().to_string()),
            (
                "attempt",
                pending.map_or(0, |p| p.retry_attempts).to_string(),
            ),
            (
                "auto_retry",
                pending.is_some_and(|p| p.auto_retry).to_string(),
            ),
            (
                "is_system",
                pending.is_some_and(|p| p.is_system).to_string(),
            ),
            (
                "image_count",
                pending.map_or(0, |p| p.images.len()).to_string(),
            ),
            (
                "draft_image_count",
                self.pending_images
                    .iter()
                    .filter(|(_, data)| !data.is_empty())
                    .count()
                    .to_string(),
            ),
            ("has_draft", (!self.input.is_empty()).to_string()),
            ("queued_count", self.queued_messages.len().to_string()),
            (
                "hidden_queue_count",
                self.hidden_queued_system_messages.len().to_string(),
            ),
            ("processing", self.is_processing.to_string()),
            (
                "model_switch_pending",
                self.remote_model_switch_in_flight.to_string(),
            ),
            ("retry_armed", self.rate_limit_reset.is_some().to_string()),
        ]
    }

    pub(in crate::tui::app) fn log_recovery_event(
        &self,
        level: crate::logging::LogLevel,
        event: &str,
        reason: &str,
    ) {
        crate::logging::event(level, event, self.recovery_log_fields(reason));
    }
}
