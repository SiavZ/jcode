// Purpose: Define project and global goals, milestone tracking, catch-up state and the shared task type exports.
// Invariants: Sanitize goal IDs with a nonempty fallback and resolve the current milestone by its stored identifier.
// Outbound module/file tree:
// crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-task-types/src/assessment.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-app-core/src/mobile_push_tests/payload_tests.rs
// ├── crates/jcode-base/src/goal.rs
// ├── crates/jcode-base/src/goal/store.rs
// ├── crates/jcode-todo-policy/src/completion_report.rs
// ├── crates/jcode-todo-policy/src/completion_report_tests.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup/state.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/followup_tests/delivery.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/lane_dependency_tests.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/messages/tests.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-todo-policy/src/reminder_tests.rs
// ├── crates/jcode-todo-policy/src/stages.rs
// ├── crates/jcode-todo-policy/src/stages/lane_sync_tests.rs
// ├── crates/jcode-todo-policy/src/stages/layout.rs
// ├── crates/jcode-todo-policy/src/stages/native.rs
// ├── crates/jcode-todo-policy/src/store.rs
// ├── crates/jcode-todo-policy/src/store/cancellation.rs
// ├── crates/jcode-todo-policy/src/store/tests.rs
// ├── crates/jcode-todo-policy/src/tests.rs
// ├── crates/jcode-todo-policy/src/tests/digest.rs
// ├── crates/jcode-todo-policy/src/throughput.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
#![deny(unsafe_code)]
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

mod assessment;
mod todo;
pub use assessment::*;
pub use todo::*;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoalScope {
    Global,
    #[default]
    Project,
}

impl GoalScope {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "global" => Some(Self::Global),
            "project" => Some(Self::Project),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Draft,
    #[default]
    Active,
    Paused,
    Blocked,
    Completed,
    Archived,
    Abandoned,
}

impl GoalStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "draft" => Some(Self::Draft),
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "blocked" => Some(Self::Blocked),
            "completed" => Some(Self::Completed),
            "archived" => Some(Self::Archived),
            "abandoned" => Some(Self::Abandoned),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
            Self::Archived => "archived",
            Self::Abandoned => "abandoned",
        }
    }

    pub fn sort_rank(self) -> u8 {
        match self {
            Self::Active => 0,
            Self::Blocked => 1,
            Self::Draft => 2,
            Self::Paused => 3,
            Self::Completed => 4,
            Self::Archived => 5,
            Self::Abandoned => 6,
        }
    }

    pub fn is_resumable(self) -> bool {
        matches!(self, Self::Active | Self::Blocked | Self::Draft)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GoalStep {
    pub id: String,
    pub content: String,
    #[serde(default = "default_pending_status")]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GoalMilestone {
    pub id: String,
    pub title: String,
    #[serde(default = "default_pending_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<GoalStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoalUpdate {
    pub at: DateTime<Utc>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Goal {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub scope: GoalScope,
    #[serde(default)]
    pub status: GoalStatus,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub why: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub success_criteria: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<GoalMilestone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blockers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_milestone_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_percent: Option<u8>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updates: Vec<GoalUpdate>,
}

impl Goal {
    pub fn new(title: &str, scope: GoalScope) -> Self {
        let now = Utc::now();
        let trimmed = title.trim();
        Self {
            id: sanitize_goal_id(trimmed),
            title: trimmed.to_string(),
            scope,
            status: GoalStatus::Active,
            description: String::new(),
            why: String::new(),
            success_criteria: Vec::new(),
            milestones: Vec::new(),
            next_steps: Vec::new(),
            blockers: Vec::new(),
            current_milestone_id: None,
            progress_percent: None,
            created_at: now,
            updated_at: now,
            updates: Vec::new(),
        }
    }

    pub fn current_milestone(&self) -> Option<&GoalMilestone> {
        let current_id = self.current_milestone_id.as_deref()?;
        self.milestones.iter().find(|m| m.id == current_id)
    }
}

pub fn sanitize_goal_id(id: &str) -> String {
    let slug = slugify(id);
    if slug.is_empty() {
        "goal".to_string()
    } else {
        slug
    }
}

fn slugify(input: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
            prev_dash = false;
        } else if !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}

fn default_pending_status() -> String {
    "pending".to_string()
}

use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedCatchupState {
    #[serde(default)]
    pub seen_at_ms_by_session: HashMap<String, i64>,
}

#[derive(Debug, Clone)]
pub struct CatchupBrief {
    pub reason: String,
    pub tags: Vec<String>,
    pub last_user_prompt: Option<String>,
    pub activity_steps: Vec<String>,
    pub files_touched: Vec<String>,
    pub tool_counts: Vec<(String, usize)>,
    pub validation_notes: Vec<String>,
    pub latest_agent_response: Option<String>,
    pub needs_from_user: String,
    pub updated_at: DateTime<Utc>,
}

#[cfg(test)]
mod semantic_state_tests {
    use super::*;

    #[test]
    fn todo_waiting_on_is_backward_compatible_and_nullable() {
        let old =
            serde_json::json!({"id":"a", "content":"A", "status":"pending", "priority":"high"});
        let todo: TodoItem = serde_json::from_value(old.clone()).unwrap();
        assert!(todo.waiting_on.is_empty());
        assert!(
            serde_json::to_value(&todo)
                .unwrap()
                .get("waiting_on")
                .is_none()
        );
        for value in [
            serde_json::Value::Null,
            serde_json::json!([]),
            serde_json::json!(["task-a"]),
        ] {
            let mut payload = old.clone();
            payload["waiting_on"] = value.clone();
            let todo: TodoItem = serde_json::from_value(payload).unwrap();
            assert_eq!(
                todo.waiting_on,
                if value.is_null() {
                    vec![]
                } else {
                    serde_json::from_value::<Vec<String>>(value).unwrap()
                }
            );
        }
        for invalid in [
            serde_json::json!(42),
            serde_json::json!([null]),
            serde_json::json!({"task": "a"}),
        ] {
            let mut payload = old.clone();
            payload["waiting_on"] = invalid;
            assert!(serde_json::from_value::<TodoItem>(payload).is_err());
        }
    }

    #[test]
    fn legacy_item_blockers_are_ignored_on_load() {
        let todo: TodoItem = serde_json::from_value(serde_json::json!({
            "id": "a", "content": "A", "status": "pending", "priority": "high",
            "external_blocker": {"reason": "old", "review_at": "2020-01-01T00:00:00Z"},
            "completely_blocked": {"reason": "old"}
        }))
        .unwrap();
        assert_eq!(todo.requires_user_auth, None);
        let saved = serde_json::to_value(&todo).unwrap();
        assert!(saved.get("external_blocker").is_none());
        assert!(saved.get("completely_blocked").is_none());
        assert!(
            serde_json::from_value::<TodoUserAuth>(serde_json::json!({"reason": " "})).is_err()
        );
    }

    #[test]
    fn states_serialize_as_snake_case_strings() {
        assert_eq!(
            serde_json::to_value(IntentUnderstanding::Clear).unwrap(),
            "clear"
        );
        assert_eq!(
            serde_json::to_value(DeliveryState::Delivered).unwrap(),
            "delivered"
        );
        assert_eq!(
            serde_json::to_value(Difficulty::OpenEnded).unwrap(),
            "open_ended"
        );
        assert_eq!(
            serde_json::to_value(FeedbackLoopRelevance::AcceptanceAligned).unwrap(),
            "acceptance_aligned"
        );
        assert_eq!(
            serde_json::to_value(FeedbackLoopRelevance::Synthetic).unwrap(),
            "synthetic"
        );
        assert_eq!(
            serde_json::to_value(FeedbackLoopRelevance::AcceptanceBlocked).unwrap(),
            "acceptance_blocked"
        );
        assert_eq!(
            serde_json::to_value(FeedbackLoopCoverage::EdgeAndIntegrationPaths).unwrap(),
            "edge_and_integration_paths"
        );
        assert_eq!(
            serde_json::to_value(Autonomy::NecessaryFollowthrough).unwrap(),
            "necessary_followthrough"
        );
    }

    #[test]
    fn states_round_trip_and_parse_case_insensitively() {
        for state in [
            FeedbackLoopState::Absent,
            FeedbackLoopState::Weak,
            FeedbackLoopState::Usable,
            FeedbackLoopState::Strong,
            FeedbackLoopState::Closed,
        ] {
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(
                serde_json::from_str::<FeedbackLoopState>(&json).unwrap(),
                state
            );
            assert_eq!(FeedbackLoopState::parse(state.as_str()), Some(state));
            assert_eq!(
                FeedbackLoopState::parse(&state.as_str().to_ascii_uppercase()),
                Some(state)
            );
        }
    }

    #[test]
    fn states_reject_invalid_and_numeric_values() {
        assert!(serde_json::from_str::<ConfidenceState>("\"bogus\"").is_err());
        assert!(serde_json::from_str::<ConfidenceState>("85").is_err());
        assert!(serde_json::from_str::<ConfidenceState>("\"85\"").is_err());
        assert!(serde_json::from_str::<IntentUnderstanding>("\"complete\"").is_err());
        assert!(serde_json::from_str::<IntentUnderstanding>("97").is_err());
    }

    #[test]
    fn state_ordering_and_levels_match() {
        assert!(IntentUnderstanding::Uncertain < IntentUnderstanding::Partial);
        assert!(IntentUnderstanding::Partial < IntentUnderstanding::Clear);
        assert!(ConfidenceState::Speculative < ConfidenceState::Verified);
        assert!(DeliveryState::Undelivered < DeliveryState::PartiallyDelivered);
        assert!(DeliveryState::PartiallyDelivered < DeliveryState::Delivered);
        assert!(FeedbackLoopRelevance::Indirect < FeedbackLoopRelevance::Synthetic);
        assert!(FeedbackLoopRelevance::Synthetic < FeedbackLoopRelevance::Representative);
        assert!(FeedbackLoopRelevance::Representative < FeedbackLoopRelevance::AcceptanceBlocked);
        assert!(
            FeedbackLoopRelevance::AcceptanceBlocked < FeedbackLoopRelevance::AcceptanceAligned
        );
        for state in [
            ConfidenceState::Speculative,
            ConfidenceState::Plausible,
            ConfidenceState::Validated,
            ConfidenceState::Verified,
        ] {
            assert_eq!(ConfidenceState::from_level(state.level()), state);
        }
    }

    #[test]
    fn goal_serializes_new_field_names_only() {
        let goal = TodoGoal {
            delivery_state: Some(DeliveryState::Undelivered),
            difficulty: Some(Difficulty::Involved),
            autonomy: Some(Autonomy::Proactive),
            ..Default::default()
        };
        let json = serde_json::to_value(&goal).unwrap();
        assert_eq!(json["delivery_state"], "undelivered");
        assert_eq!(json["difficulty"], "involved");
        assert_eq!(json["autonomy"], "proactive");
        assert!(json.get("end_to_end_ownership").is_none());
    }

    #[test]
    fn legacy_delivery_and_verification_migrate_independently() {
        for (label, delivery, verification) in [
            ("not_started", DeliveryState::Undelivered, None),
            ("change_made", DeliveryState::Undelivered, None),
            ("integrated", DeliveryState::Undelivered, None),
            (
                "workflow_validated",
                DeliveryState::Undelivered,
                Some(VerificationState::CheckedEndToEnd),
            ),
            ("outcome_delivered", DeliveryState::Delivered, None),
        ] {
            let goal: TodoGoal =
                serde_json::from_value(serde_json::json!({ "end_to_end_ownership": label }))
                    .unwrap();
            assert_eq!(
                (goal.delivery_state, goal.verification_state),
                (Some(delivery), verification)
            );
            assert!(DeliveryState::parse(label).is_none()); // legacy input is read-only
        }
        let goal: TodoGoal = serde_json::from_value(serde_json::json!({
            "delivery_state": "workflow_validated",
            "verification_state": "checked_in_isolation",
            "end_to_end_ownership_history": ["not_started", "integrated", "workflow_validated", "outcome_delivered"],
            "verification_state_history": ["checked_in_isolation"]
        })).unwrap();
        assert_eq!(
            goal.verification_state,
            Some(VerificationState::CheckedInIsolation)
        );
        assert_eq!(
            goal.delivery_state_history,
            [DeliveryState::Undelivered, DeliveryState::Delivered]
        );
        assert_eq!(
            goal.verification_state_history,
            [
                VerificationState::CheckedEndToEnd,
                VerificationState::CheckedInIsolation
            ]
        );
        let saved = serde_json::to_string(&goal).unwrap();
        assert_eq!(serde_json::from_str::<TodoGoal>(&saved).unwrap(), goal);
        assert!(!saved.contains("workflow_validated"));
        assert_eq!(
            serde_json::from_str::<TodoGoal>("{}").unwrap(),
            TodoGoal::default()
        );
    }

    #[test]
    fn legacy_goal_field_alias_deserializes() {
        let field: TodoGoalField = serde_json::from_str("\"end_to_end_ownership\"").unwrap();
        assert_eq!(field, TodoGoalField::DeliveryState);
    }
}
