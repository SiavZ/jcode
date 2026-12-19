// Purpose: Define numeric todo score summaries and accumulate todo updates for one telemetry session.
// Invariants: Accept only numeric scores and counts, clamp scores to 100 and saturate counters.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/todo_state.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/todo_state.rs
// └── crates/jcode-telemetry-core/src/lib.rs
/// A distribution-safe numeric summary. Callers provide only scores, never the
/// todo, goal, plan, or feedback-loop text those scores describe.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TelemetryScoreSummary {
    pub min: Option<u8>,
    pub mean: Option<f64>,
    pub count: u32,
}

impl TelemetryScoreSummary {
    pub fn from_scores(scores: impl IntoIterator<Item = u8>) -> Self {
        let mut min = None;
        let mut sum = 0_u64;
        let mut count = 0_u32;
        for score in scores {
            let score = score.min(100);
            min = Some(min.map_or(score, |current: u8| current.min(score)));
            sum = sum.saturating_add(u64::from(score));
            count = count.saturating_add(1);
        }
        Self {
            min,
            mean: (count > 0).then(|| sum as f64 / f64::from(count)),
            count,
        }
    }
}

/// Numeric-only state derived by the todo tool from its persisted before/after
/// models. Text and item identifiers are intentionally absent from this API.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TodoTelemetryUpdate {
    pub todos_created: u32,
    pub todos_completed: u32,
    pub todos_abandoned: u32,
    pub current_incomplete: u32,
    pub list_size: u32,
    pub groups_completed: u32,
    pub groups_total: u32,
    pub confidence: TelemetryScoreSummary,
    pub completion_confidence: TelemetryScoreSummary,
    pub understands_user_intent: TelemetryScoreSummary,
    pub closed_feedback_loop: TelemetryScoreSummary,
    pub feedback_loop_relevance: TelemetryScoreSummary,
    pub feedback_loop_coverage: TelemetryScoreSummary,
    pub end_to_end_ownership: TelemetryScoreSummary,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TodoSessionTelemetry {
    pub(crate) todo_updates: u32,
    pub(crate) todos_created: u32,
    pub(crate) todos_completed: u32,
    pub(crate) removed_incomplete: u32,
    pub(crate) current_incomplete: u32,
    pub(crate) groups_completed: u32,
    pub(crate) groups_total: u32,
    pub(crate) max_todo_list_size: u32,
    pub(crate) confidence: TelemetryScoreSummary,
    pub(crate) completion_confidence: TelemetryScoreSummary,
    pub(crate) understands_user_intent: TelemetryScoreSummary,
    pub(crate) closed_feedback_loop: TelemetryScoreSummary,
    pub(crate) feedback_loop_relevance: TelemetryScoreSummary,
    pub(crate) feedback_loop_coverage: TelemetryScoreSummary,
    pub(crate) end_to_end_ownership: TelemetryScoreSummary,
}

impl TodoSessionTelemetry {
    pub(crate) fn record(&mut self, update: TodoTelemetryUpdate) {
        self.todos_created = self.todos_created.saturating_add(update.todos_created);
        self.todos_completed = self.todos_completed.saturating_add(update.todos_completed);
        self.removed_incomplete = self
            .removed_incomplete
            .saturating_add(update.todos_abandoned);
        self.current_incomplete = update.current_incomplete;
        self.groups_completed = update.groups_completed;
        self.groups_total = update.groups_total;
        self.max_todo_list_size = self.max_todo_list_size.max(update.list_size);
        self.confidence = update.confidence;
        self.completion_confidence = update.completion_confidence;
        self.understands_user_intent = update.understands_user_intent;
        self.closed_feedback_loop = update.closed_feedback_loop;
        self.feedback_loop_relevance = update.feedback_loop_relevance;
        self.feedback_loop_coverage = update.feedback_loop_coverage;
        self.end_to_end_ownership = update.end_to_end_ownership;
    }

    pub(crate) fn abandoned(&self) -> u32 {
        self.removed_incomplete
            .saturating_add(self.current_incomplete)
    }
}
