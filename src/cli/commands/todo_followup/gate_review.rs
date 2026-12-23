// Purpose: Build the deferred quality review and the todo follow-up prompts for a run.
// Invariants: Observations are cleared only after their review can be built.
// Outbound module/file tree:
// src/cli/commands/todo_followup/gate_review.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── src/cli/commands/todo_followup.rs
use super::RunAutoPokeFollowUp;

/// Build the deferred quality-check reminder for a headless run, consuming the
/// turn's observation log.
///
/// The log is cleared after a review can be built, so one turn's points cannot
/// be raised again against the next turn's work. Failed context loads are logged
/// and leave the observations intact for a later attempt.
pub(in crate::cli::commands) fn take_run_gate_digest(
    session_id: &str,
    already_delivered: bool,
) -> Option<String> {
    if already_delivered {
        return None;
    }
    let observations = match crate::todo::load_gate_observations(session_id) {
        Ok(observations) => observations,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load quality observations for {session_id}: {error}"
            ));
            return None;
        }
    };
    if observations.is_empty() {
        return None;
    }
    let (plan, goals) = run_review_context(session_id)?;
    let digest = crate::todo::build_gate_digest(&observations, &plan, &goals);
    if let Err(error) = crate::todo::clear_gate_observations(session_id) {
        crate::logging::warn(&format!(
            "Cannot clear quality observations for {session_id}: {error}"
        ));
    }
    digest
}

fn run_review_context(
    session_id: &str,
) -> Option<(crate::todo::TodoPlan, Vec<crate::todo::TodoGoal>)> {
    let plan = match crate::todo::load_plan(session_id) {
        Ok(plan) => plan,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load todo review plan for {session_id}: {error}"
            ));
            return None;
        }
    };
    let goals = match crate::todo::load_goals(session_id) {
        Ok(goals) => goals,
        Err(error) => {
            crate::logging::warn(&format!(
                "Cannot load todo review goals for {session_id}: {error}"
            ));
            return None;
        }
    };
    Some((plan, goals))
}

/// Consume the observation log only once the turn has actually ended.
///
/// `take_run_gate_digest` clears the log, so calling it while todos are still
/// open would destroy the reminder: auto-poke iterates many times with open work
/// on a long run, and the incomplete-todo follow-up takes precedence, so the
/// digest string would be dropped on the floor with the log already emptied.
pub(in crate::cli::commands) fn take_run_gate_digest_if_turn_ended(
    session_id: &str,
    already_delivered: bool,
    todos: &[crate::todo::TodoItem],
    enabled: bool,
) -> Option<String> {
    if !enabled {
        if let Err(error) = crate::todo::clear_gate_observations(session_id) {
            crate::logging::warn(&format!(
                "Cannot clear quality observations for {session_id}: {error}"
            ));
        }
        return None;
    }
    let work_remains = todos.iter().any(|todo| {
        !crate::todo::todo_status_is_completed(&todo.status)
            && !crate::todo::todo_status_is_cancelled(&todo.status)
    });
    if work_remains {
        return None;
    }
    take_run_gate_digest(session_id, already_delivered)
}

pub(in crate::cli::commands) fn build_run_auto_poke_follow_up_from_todos(
    quality_reviews_enabled: bool,
    todos: &[crate::todo::TodoItem],
    confidence_spike_challenged: bool,
    gate_digest: Option<String>,
) -> Option<RunAutoPokeFollowUp> {
    let incomplete: Vec<_> = todos
        .iter()
        .filter(|todo| {
            !crate::todo::todo_status_is_completed(&todo.status)
                && !crate::todo::todo_status_is_cancelled(&todo.status)
        })
        .cloned()
        .collect();
    if !incomplete.is_empty() {
        return Some(RunAutoPokeFollowUp::Incomplete {
            count: incomplete.len(),
            message: build_run_poke_message(&incomplete),
        });
    }
    if !quality_reviews_enabled {
        return None;
    }
    // Verify the weak points before judging completion confidence: the digest
    // may prompt work that changes those very assessments.
    if let Some(message) = gate_digest {
        return Some(RunAutoPokeFollowUp::GateDigest { message });
    }
    if !todos.is_empty()
        && let Some((message, confidence_spike_challenge)) =
            build_run_todo_validation_message(todos, !confidence_spike_challenged)
    {
        return Some(RunAutoPokeFollowUp::ConfidenceSummary {
            total_todos: todos.len(),
            message,
            confidence_spike_challenge,
        });
    }
    None
}

fn build_run_poke_message(incomplete: &[crate::todo::TodoItem]) -> String {
    crate::todo::build_auto_poke_message(incomplete.len())
}

fn build_run_todo_validation_message(
    todos: &[crate::todo::TodoItem],
    allow_confidence_spike_challenge: bool,
) -> Option<(String, bool)> {
    let completed: Vec<&crate::todo::TodoItem> = todos
        .iter()
        .filter(|todo| crate::todo::todo_status_is_completed(&todo.status))
        .collect();
    if completed.is_empty() {
        return None;
    }

    let completion_confidence_needs_validation = completed
        .iter()
        .any(|todo| !crate::todo::completion_confidence_passes(todo.completion_confidence));
    let confidence_spike_detected =
        allow_confidence_spike_challenge && !crate::todo::spike_completed_todos(todos).is_empty();

    if !completion_confidence_needs_validation && !confidence_spike_detected {
        // Nothing actionable: completing the loop with a generic summary just
        // spends tokens on "all good" theater, so send nothing and end the run.
        return None;
    }

    if completion_confidence_needs_validation {
        crate::telemetry::record_todo_gate(crate::telemetry::TodoGateKind::Completion);
        Some((
            crate::todo::build_todo_completion_continuation_message(todos),
            false,
        ))
    } else {
        crate::telemetry::record_todo_gate(crate::telemetry::TodoGateKind::ConfidenceSpike);
        Some((
            crate::todo::build_todo_confidence_spike_continuation_message(todos),
            true,
        ))
    }
}
