// Purpose: Record weak assessments and combine repeated observations into one turn-end reminder.
// Invariants: Group observations by kind and goal and distinguish late improvements from unresolved checks.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/store/tests.rs
// └── crates/jcode-todo-policy/src/tests/digest.rs
use crate::messages::TODO_GATE_DIGEST_PREFIX;
use crate::quality::*;
use jcode_task_types::{TodoGoal, TodoPlan};
use serde::{Deserialize, Serialize};

/// Which deferred quality check a recorded observation came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateObservationKind {
    IntentUnderstanding,
    ClosedFeedbackLoop,
    FeedbackLoopRelevance,
    FeedbackLoopCoverage,
    FeedbackLoopTraceability,
}

/// A point during the turn that would previously have interrupted the model
/// with a quality-gate continuation.
///
/// Recording instead of interrupting is the whole point: assessments like
/// intent understanding start low and rise as the agent explores the codebase,
/// so a check that fires the moment a score is low mostly punishes agents that
/// are already in the process of fixing it. These observations are replayed
/// once at turn end and filtered against the final scores, so only the points
/// that never resolved are surfaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateObservation {
    pub kind: GateObservationKind,
    /// Todo group for goal-scoped observations; `None` for plan-level ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The semantic state observed when this point was flagged, as its string
    /// form. Legacy logs stored a numeric `score`; those entries load with
    /// `state: None`, which the digest already treats as an unresolved point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

/// Whether the state behind this observation has since reached its bar.
///
/// This no longer suppresses the observation: a loop that closed only after
/// work was already underway did not govern the work done before it. It selects
/// the wording instead, so a late climb is described as a coverage gap rather
/// than as a goal that never had a loop at all.
fn observation_score_later_cleared(
    observation: &GateObservation,
    plan: &TodoPlan,
    goals: &[TodoGoal],
) -> bool {
    match observation.kind {
        GateObservationKind::IntentUnderstanding => {
            intent_understanding_passes(plan.understands_user_intent)
        }
        GateObservationKind::ClosedFeedbackLoop => feedback_loop_passes(
            goals
                .iter()
                .find(|goal| normalized_group(goal.group.as_deref()) == observation.group)
                .and_then(|goal| goal.closed_feedback_loop),
        ),
        GateObservationKind::FeedbackLoopRelevance => goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == observation.group)
            .is_some_and(feedback_loop_relevance_passes),
        GateObservationKind::FeedbackLoopCoverage => goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == observation.group)
            .is_some_and(feedback_loop_coverage_passes),
        GateObservationKind::FeedbackLoopTraceability => goals
            .iter()
            .find(|goal| normalized_group(goal.group.as_deref()) == observation.group)
            .is_some_and(feedback_loop_traceability_passes),
    }
}

/// Build the turn-end reminder from this turn's recorded observations.
///
/// Every point recorded during the turn is surfaced, including ones whose score
/// later rose past the threshold. A late climb is exactly the case worth
/// raising: if the goal had no measurable loop while the work was being done,
/// that work never benefited from the better loop the agent eventually wrote
/// down, so the score reads as passing while the result behind it is unchecked.
/// The score still decides the wording, so a late climb is asked to extend its
/// loop back over the earlier work rather than being told it has no loop.
///
/// Repeats of the same point collapse into one line with a count, so a long
/// iterative turn cannot generate a wall of duplicates. Returns `None` when
/// nothing was recorded.
pub fn build_gate_digest(
    observations: &[GateObservation],
    plan: &TodoPlan,
    goals: &[TodoGoal],
) -> Option<String> {
    // (kind, group, times flagged, score later cleared)
    let mut points: Vec<(GateObservationKind, Option<String>, usize, bool)> = Vec::new();
    for observation in observations {
        let cleared = observation_score_later_cleared(observation, plan, goals);
        match points
            .iter_mut()
            .find(|(kind, group, _, _)| *kind == observation.kind && *group == observation.group)
        {
            Some((_, _, count, _)) => *count += 1,
            None => points.push((observation.kind, observation.group.clone(), 1, cleared)),
        }
    }
    if points.is_empty() {
        return None;
    }

    let mut message = String::from(TODO_GATE_DIGEST_PREFIX);
    for (kind, group, count, cleared) in &points {
        let label = match group {
            Some(group) => format!(" for \"{group}\""),
            None => String::new(),
        };
        let detail = match (kind, cleared) {
            (GateObservationKind::IntentUnderstanding, false) => {
                "your understanding of what the user actually wants never became solid. Re-read the request, confirm the work you did matches it, and state any interpretation you had to guess at.".to_string()
            }
            (GateObservationKind::IntentUnderstanding, true) => {
                "you started this work without understanding what the user actually wants, and only settled it later. Re-check the work you did before it settled against the request you now understand, and state any interpretation you had to guess at.".to_string()
            }
            (GateObservationKind::ClosedFeedbackLoop, false) => {
                format!(
                    "the goal{} never closed its feedback loop: no observation reported back on whether the work satisfied the requirements. Confirm the result is actually better, with concrete evidence rather than inspection.",
                    label
                )
            }
            (GateObservationKind::ClosedFeedbackLoop, true) => {
                format!(
                    "the goal{} was worked on before its feedback loop was closed, so the loop you ended up with never ran over that earlier work. Run it over the whole result now and report what it actually reported back.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopRelevance, false) => {
                format!(
                    "the checks{} did not directly represent how the result will be used or accepted. Exercise the real project's public interfaces, integration boundaries, or end-user acceptance path and report the observed behavior. A custom harness, stub, mock, copied source, or synthetic fixture is useful evidence but cannot replace that path; if the real path is externally blocked, record that constraint honestly.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopRelevance, true) => {
                format!(
                    "the representative checks{} were identified only after earlier work was done. Run them over the whole result now, including public interfaces and integration boundaries.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopCoverage, false) => {
                format!(
                    "the checks{} covered too narrow a path. Exercise the main workflows, edge cases, packaging, integration paths, and likely failure modes that could invalidate the result.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopCoverage, true) => {
                format!(
                    "the broader checks{} were identified only after earlier work was done. Run them over the whole result now, including edge cases, packaging, integration paths, and likely failure modes.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopTraceability, false) => {
                format!(
                    "the checks{} were not traced to every explicit requirement and changed public output. Map each one to a concrete check and report the observed result; aggregate test counts do not establish this mapping.",
                    label
                )
            }
            (GateObservationKind::FeedbackLoopTraceability, true) => {
                format!(
                    "complete requirement-to-check traceability{} was identified only after earlier work was done. Run every mapped check over the whole result now and report what each requirement and changed public output actually did.",
                    label
                )
            }
        };
        let repeats = if *count > 1 {
            format!(" (flagged {} times this turn)", count)
        } else {
            String::new()
        };
        message.push_str(&format!("\n- {}{}", detail, repeats));
    }
    message.push_str(
        "\nAddress the points above, then update the todo tool with the assessments that reflect what you verified.",
    );
    Some(message)
}
