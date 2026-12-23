// Purpose: Name the provider in run reports and describe todo follow-ups.
// Invariants: A local profile is reported by its own name, not by the shared OpenRouter slot.
// Outbound module/file tree:
// src/cli/commands/run_output.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: serde_json [runtime]
// └── src/cli/commands/todo_followup.rs
use super::todo_followup::{RunAutoPokeFollowUp, RunFollowUps};

/// Provider id for `jcode run --json`/`--ndjson` output.
///
/// Every direct OpenAI-compatible profile (Ollama, LM Studio, DeepSeek, custom
/// endpoints, ...) runs on the OpenRouter transport, whose `name()` is the
/// fixed slot id `openrouter`. Reporting that attributed purely local runs to
/// a paid third-party aggregator (#804). The session already records the
/// resolved route identity, so prefer it for that slot and leave every other
/// provider's established value unchanged.
pub(super) fn run_report_provider_name(
    provider: &dyn crate::provider::Provider,
    session_provider_key: Option<&str>,
) -> String {
    let name = provider.name();
    if name.eq_ignore_ascii_case("openrouter")
        && let Some(key) = session_provider_key
            .map(str::trim)
            .filter(|key| !key.is_empty())
    {
        return key.to_string();
    }
    name.to_string()
}

pub(super) fn follow_up_output(
    action: RunAutoPokeFollowUp,
    session_id: &str,
    state: &RunFollowUps,
) -> (Option<String>, Option<String>, serde_json::Value) {
    use RunAutoPokeFollowUp::*;
    use serde_json::json;

    let (message, notice, mut event) = match action {
        Stopped { reason, notice, mut details } => {
            details["type"] = json!("auto_poke_stopped");
            details["reason"] = json!(reason);
            details["message"] = json!(notice);
            details["session_id"] = json!(session_id);
            return (None, Some(notice), details);
        }
        DependencyResolved(message) => (message, None, json!({"type": "auto_poke_dependency_resolved"})),
        GoalDelivery(message) => (
            message, Some("Continuing because a requested goal is still undelivered.".into()),
            json!({"type": "auto_poke_goal_delivery"}),
        ),
        GateDigest { message } => (
            message,
            Some("We asked the agent to double-check this turn's weak points. Set JCODE_RUN_AUTO_POKE=0 to disable.".into()),
            json!({"type": "auto_poke_gate_digest"}),
        ),
        ConfidenceSummary { total_todos, message, confidence_spike_challenge } => (
            message,
            Some("Todos are done. Asking the agent for a final confidence check. Set JCODE_RUN_AUTO_POKE=0 to disable.".into()),
            json!({"type": "auto_poke_confidence_summary", "todos": total_todos,
                "confidence_spike_challenge": confidence_spike_challenge}),
        ),
        Incomplete { count, message } => {
            let attempt = state.incomplete.attempts_used();
            (
                message,
                Some(format!("{count} incomplete todo(s). {}", state.incomplete.countdown())),
                json!({"type": "auto_poke", "attempt": attempt,
                    "attempts_remaining": crate::todo::INCOMPLETE_TODO_MAX_ATTEMPTS.saturating_sub(attempt),
                    "incomplete_todos": count}),
            )
        }
    };
    event["session_id"] = json!(session_id);
    event["message"] = json!(message);
    (Some(message), notice, event)
}
