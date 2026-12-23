// Purpose: Define todo items, plans, grouped goals and change histories with legacy data migration.
// Invariants: Reject blank auth reasons and invalid stages. Preserve verification evidence independently of legacy delivery names.
// Outbound module/file tree:
// crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-task-types/src/assessment.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/fanout.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/resync.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link/tests/assignments.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_execution_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_lane_dependency_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_name_tests.rs
// ├── crates/jcode-app-core/src/tool/todo_names.rs
// ├── crates/jcode-app-core/src/tool/todo_tests.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/replay_export/todos.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge/tests.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/markdown.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/payload.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify.rs
// ├── crates/jcode-tui/src/tui/app/turn_notify/tests.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
use crate::assessment::*;
use serde::{Deserialize, Serialize};

/// The todo is paused until the user completes an authentication the agent
/// has no access to (a login, 2FA prompt, or credential). Not for approvals
/// or decisions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoUserAuth {
    #[serde(deserialize_with = "deserialize_nonempty_auth_reason")]
    pub reason: String,
}

fn deserialize_nonempty_auth_reason<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    if value.trim().is_empty() {
        return Err(serde::de::Error::custom(
            "requires_user_auth reason must be nonempty",
        ));
    }
    Ok(value)
}

/// `TodoItem::lane_owner` value that requests an auto-spawned swarm worker.
pub const LANE_OWNER_WORKER: &str = "worker";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub content: String,
    pub status: String,
    pub priority: String,
    pub id: String,
    /// Optional group label. Todos that share a group are displayed together
    /// under a single header. Use one group per coherent goal; when work is
    /// steered into a new area, start a new group instead of renaming.
    /// Also accepted as `lane`: the lane this todo belongs to.
    #[serde(default, alias = "lane", skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Explicit prerequisite todo IDs for this lane. `None` retains the default
    /// phase barrier. All lane members carry the same nonempty list, referring
    /// only to todos in earlier phases by first appearance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_after: Option<Vec<String>>,
    /// Who runs this lane: [`LANE_OWNER_WORKER`] makes the swarm server spawn a
    /// dedicated worker as soon as the lane is ready; anything else (default)
    /// means this todo list's own agent runs it. Lane-wide, like `lane_after`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_owner: Option<String>,
    /// Forward-looking evidence state that this todo can be completed
    /// correctly. Legacy sessions stored a 0-100 score; numbers map onto the
    /// closest state on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<ConfidenceState>,
    /// Evidence state recorded when the todo is marked completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_confidence: Option<ConfidenceState>,
    /// Every distinct confidence state this todo has carried, oldest first,
    /// ending with the current one. Maintained by the todo tool (not the
    /// model): the first entry is the planning-time assessment, later entries
    /// record how it evolved while the item was worked on. This preserves the
    /// planning signal even after the model overwrites `confidence` when
    /// marking the item done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confidence_history: Vec<ConfidenceState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_by: Vec<String>,
    /// Existing background task or durable swarm await IDs in this session.
    /// Dependencies block only while pending, never after completion or timeout.
    /// An empty array or null clears dependencies.
    #[serde(
        default,
        deserialize_with = "deserialize_waiting_on",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub waiting_on: Vec<String>,
    /// Why this todo waits on `waiting_on`. The tool boundary presents the
    /// pair as one `{ids, reason}` object. Meaningless without dependencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
    /// Paused until the user authenticates. Items have no other block: legacy
    /// `external_blocker` and `completely_blocked` fields are ignored on load,
    /// so old sessions resume as ordinary actionable work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_user_auth: Option<TodoUserAuth>,
    /// Worker session ID, or reserved `@self` for an explicit start by this
    /// todo list's agent. Absence means ownership is unknown, not local.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_to: Option<String>,
    /// Optional execution stage. Stages run in order: stage 2 starts only
    /// after every todo in stage 1 is done. Inside a stage, todos that share a
    /// `group` form one lane that runs in list order, and different lanes run
    /// in parallel. `None` means "sequential in list order". Deliberately a
    /// plain number. Optional `lane_after` narrows the default phase barrier
    /// to explicit earlier-phase prerequisites. Older sessions stored this as `wave`.
    #[serde(
        default,
        alias = "wave",
        alias = "phase",
        deserialize_with = "deserialize_optional_stage",
        skip_serializing_if = "Option::is_none"
    )]
    pub stage: Option<u32>,
    /// Optional longer brief: file paths, acceptance criteria, context. Never
    /// drawn on the todo card (which shows only the short `content` title),
    /// but appended to a swarm worker's assignment so short titles do not
    /// starve workers of context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

fn deserialize_waiting_on<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<Vec<String>>::deserialize(deserializer)? {
        Some(dependencies) => Ok(dependencies),
        // Null explicitly clears dependency references, just like an empty list.
        None => Ok(Vec::new()),
    }
}

/// Accept `2`, `2.0`, `"2"`, `"stage 2"`, `""`, or `null` for a todo stage.
/// Zero and unparseable values read as absent rather than failing the whole
/// todo write, so a sloppy stage can never cost the model its plan.
fn deserialize_optional_stage<'de, D>(deserializer: D) -> Result<Option<u32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| parse_stage_value(&value)))
}

pub fn parse_stage_value(value: &serde_json::Value) -> Option<u32> {
    let stage = match value {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64))?,
        serde_json::Value::String(s) => {
            let digits = s
                .split(|c: char| !c.is_ascii_digit())
                .find(|part| !part.is_empty())?;
            let Ok(stage) = digits.parse::<u64>() else {
                return None;
            };
            stage
        }
        _ => return None,
    };
    match u32::try_from(stage) {
        Ok(stage) if stage > 0 => Some(stage),
        _ => None,
    }
}

#[test]
fn stage_accepts_only_positive_in_range_values() {
    use serde_json::json;
    assert_eq!(parse_stage_value(&json!("stage 02 of 3")), Some(2));
    assert_eq!(parse_stage_value(&json!(2.6)), Some(3));
    assert_eq!(parse_stage_value(&json!(u32::MAX)), Some(u32::MAX));
    for value in [
        json!(0),
        json!(""),
        json!("0"),
        json!("4294967296"),
        json!(4294967296_u64),
    ] {
        assert_eq!(parse_stage_value(&value), None);
    }
}

/// Relevance to the original request, not to the most recent subtask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentRelevance {
    Requested,
    Necessary,
    Related,
    Optional,
}

impl IntentRelevance {
    pub fn actionable(self) -> bool {
        matches!(self, Self::Requested | Self::Necessary | Self::Related)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Necessary => "necessary",
            Self::Related => "related",
            Self::Optional => "optional",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FutureDirection {
    pub name: String,
    pub relevance: IntentRelevance,
    /// Tool-assigned expansion round. Absent for suggestions kept as notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_in: Option<u8>,
}

/// Plan-level understanding of what the user actually wants, covering the
/// whole todo list rather than one group.
///
/// Intent is a property of the request, not of an individual group of steps,
/// so it is recorded once per plan: what the user is really after, and how
/// faithfully the plan and its feedback loops represent that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoPlan {
    /// Review history for this completion cycle, maintained by the todo tool.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub future_work: Vec<FutureDirection>,
    /// Short session name (a few words) chosen by the agent. Used as the
    /// session title in pickers ahead of lane names and generated titles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The user's underlying reason and desired outcome for this work, kept
    /// distinct from the agent's steps and validation loops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_intention: Option<String>,
    /// How well the agent understands what the user actually wants and how
    /// faithfully this plan represents it. It does not measure implementation
    /// progress. Older payloads stored a 0-100 score under this name or
    /// `alignment_score`; numbers map onto the closest state on load.
    #[serde(
        default,
        alias = "alignment_score",
        alias = "user_intention_alignment",
        skip_serializing_if = "Option::is_none"
    )]
    pub understands_user_intent: Option<IntentUnderstanding>,
    /// Every distinct `understands_user_intent` state this plan has carried,
    /// oldest first, ending with the current one. Maintained by the todo tool,
    /// not the model: understanding of a request typically starts low and rises
    /// as the agent explores, so the trajectory distinguishes an agent that
    /// resolved the ambiguity by investigating from one that never did.
    /// Model-supplied values are ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub understands_user_intent_history: Vec<IntentUnderstanding>,
}

/// A plan field changed by a todo-tool update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoPlanField {
    Title,
    UserIntention,
    #[serde(alias = "alignment_score", alias = "user_intention_alignment")]
    UnderstandsUserIntent,
}

/// Before/after state for the plan-level intent assessment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoPlanChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<TodoPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<TodoPlan>,
    pub fields: Vec<TodoPlanField>,
}

/// A goal-level assessment attached to a todo group (or, for an ungrouped
/// flat list, the whole list as one implicit goal with `group: None`).
///
/// A closed feedback loop is a property of an objective, not of individual
/// steps: "optimize grep latency" can close its loop because progress has a
/// metric, while "design an onboarding screen" cannot because success is a
/// taste judgment. Items like "read the auth code" have no meaningful score of
/// their own, so the score lives here instead of on `TodoItem`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct TodoGoal {
    /// Group label this goal describes. `None` covers the ungrouped list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// How much of this goal's correctness `feedback_loop` can report on its
    /// own, without the agent's judgment or the user's. Legacy sessions stored
    /// a 0-100 score; numbers map onto the closest state on load.
    #[serde(
        default,
        alias = "hill_climbability",
        skip_serializing_if = "Option::is_none"
    )]
    pub closed_feedback_loop: Option<FeedbackLoopState>,
    /// Every distinct `closed_feedback_loop` state this goal has carried, oldest
    /// first. Tool-maintained; model-supplied values are ignored.
    #[serde(
        default,
        alias = "hill_climbability_history",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub closed_feedback_loop_history: Vec<FeedbackLoopState>,
    /// The concrete feedback loop used to judge whether each iteration improves
    /// the outcome (e.g. a benchmark command and the metric it reports).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_loop: Option<String>,
    /// How directly `feedback_loop` represents the public behavior and outcome
    /// the user will actually judge, rather than a proxy or internal detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_loop_relevance: Option<FeedbackLoopRelevance>,
    /// Every distinct `feedback_loop_relevance` state this goal has carried,
    /// oldest first. Tool-maintained; model-supplied values are ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feedback_loop_relevance_history: Vec<FeedbackLoopRelevance>,
    /// How broadly `feedback_loop` exercises main paths, integration boundaries,
    /// edge cases, packaging, and likely failure modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_loop_coverage: Option<FeedbackLoopCoverage>,
    /// Every distinct `feedback_loop_coverage` state this goal has carried,
    /// oldest first. Tool-maintained; model-supplied values are ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feedback_loop_coverage_history: Vec<FeedbackLoopCoverage>,
    /// Whether every explicit requirement and changed public output is mapped to
    /// a concrete check and its observed result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_loop_traceability: Option<FeedbackLoopTraceability>,
    /// Every distinct `feedback_loop_traceability` state this goal has carried,
    /// oldest first. Tool-maintained; model-supplied values are ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feedback_loop_traceability_history: Vec<FeedbackLoopTraceability>,
    /// How far the goal's result actually traveled toward the user's outcome:
    /// required on incoming goal assessments. Historical goals may omit it;
    /// missing data is distinct from an explicit assessment of `undelivered`.
    #[serde(
        default,
        alias = "end_to_end_ownership",
        skip_serializing_if = "Option::is_none"
    )]
    pub delivery_state: Option<DeliveryState>,
    /// Every distinct `delivery_state` this goal has carried, oldest first.
    /// Tool-maintained; model-supplied values are ignored.
    #[serde(
        default,
        alias = "end_to_end_ownership_history",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub delivery_state_history: Vec<DeliveryState>,
    /// What verification has actually been performed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_state: Option<VerificationState>,
    /// Distinct verification states, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verification_state_history: Vec<VerificationState>,
    /// Intrinsic difficulty of this goal. Descriptive, never gated: it only
    /// calibrates how much delivery follow-through a completion review expects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difficulty: Option<Difficulty>,
    /// How far beyond the literal request the work extended. Completion is
    /// gated at `necessary_followthrough` so consequential adjacent work is not
    /// silently left to the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<Autonomy>,
    /// How far an iterative feedback loop has progressed and, at completion,
    /// the semantic basis for stopping. This is distinct from loop quality: a
    /// perfectly measurable loop may still be actively improving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iteration_maturity: Option<IterationMaturity>,
    /// Evidence that an open-ended search has reached a defensible stopping
    /// point, such as a plateau across distinct approaches, exhausted
    /// hypotheses, or an explicit budget limit. Required only when a
    /// research or open-ended goal is marked complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopping_evidence: Option<String>,
    /// Why this goal is impossible to complete. The only way to stop
    /// continuation for unfinished work that is neither waiting nor awaiting
    /// user authorization. `None` means the goal is still being pursued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cannot_complete: Option<String>,
}

impl Serialize for TodoGoal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TodoGoal::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TodoGoal {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Inspect the old labels before the field deserializer collapses them.
        let raw = serde_json::Value::deserialize(deserializer)?;
        let legacy_checked = |v: &serde_json::Value| {
            v.as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("workflow_validated"))
        };
        let current_checked = raw
            .get("delivery_state")
            .or_else(|| raw.get("end_to_end_ownership"))
            .is_some_and(legacy_checked);
        let history_checked = raw
            .get("delivery_state_history")
            .or_else(|| raw.get("end_to_end_ownership_history"))
            .and_then(|v| v.as_array())
            .is_some_and(|v| v.iter().any(legacy_checked));
        let mut goal = TodoGoal::deserialize(raw).map_err(serde::de::Error::custom)?;
        if current_checked && goal.verification_state.is_none() {
            goal.verification_state = Some(VerificationState::CheckedEndToEnd);
        }
        if history_checked
            && !goal
                .verification_state_history
                .contains(&VerificationState::CheckedEndToEnd)
        {
            goal.verification_state_history
                .insert(0, VerificationState::CheckedEndToEnd);
        }
        let mut seen = std::collections::HashSet::new();
        goal.delivery_state_history.retain(|s| seen.insert(*s));
        Ok(goal)
    }
}

/// A goal field changed by a todo-tool update. This lets transcript renderers
/// show a concise quality-gate refinement instead of repeating the full plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoGoalField {
    #[serde(alias = "hill_climbability")]
    ClosedFeedbackLoop,
    FeedbackLoop,
    FeedbackLoopRelevance,
    FeedbackLoopCoverage,
    FeedbackLoopTraceability,
    #[serde(alias = "end_to_end_ownership")]
    DeliveryState,
    VerificationState,
    Autonomy,
    IterationMaturity,
    StoppingEvidence,
    CannotComplete,
}

/// Before/after state for one changed todo goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoGoalChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<TodoGoal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<TodoGoal>,
    pub fields: Vec<TodoGoalField>,
}
