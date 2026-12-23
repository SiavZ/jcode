// Purpose: Compose actionable reminders and validation prompts and recognize current and historical transcript wording.
// Invariants: Retain the system reminder wrapper, escape public todo names and cap named lists at six entries.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages/tests.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/src/session/render/user_input.rs
// ├── crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-todo-policy/src/digest.rs
// ├── crates/jcode-todo-policy/src/followup.rs
// ├── crates/jcode-todo-policy/src/followup_tests.rs
// ├── crates/jcode-todo-policy/src/followup_tests/handoff.rs
// ├── crates/jcode-todo-policy/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages/tests.rs
// ├── crates/jcode-todo-policy/src/ownership.rs
// ├── crates/jcode-todo-policy/src/reminder_tests.rs
// ├── crates/jcode-todo-policy/src/tests.rs
// ├── crates/jcode-todo-policy/src/tests/digest.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/ui_input/queued_messages.rs
// └── crates/jcode-tui/src/tui/ui_tests/queued_reminders.rs
use crate::directions;
use crate::quality::{completion_confidence_passes, spike_completed_todos};
use jcode_task_types::TodoItem;

/// Generic mid-task reassessment prompt. The elapsed-time policy that triggers
/// it is intentionally private so the model reassesses from evidence rather
/// than targeting a timer or evaluator boundary.
pub const TODO_LONG_SESSION_REVIEW_MESSAGE: &str = "[auto] Re-read the request. Update the todo plan and goal assessments from the evidence gathered so far. Correct anything stale or overstated, then continue the work. Do not reply or wait for the user.";
const PRE_COMPACT_TODO_LONG_SESSION_REVIEW_MESSAGE: &str = "[automated todo assessment review - not a user message] Re-read the request. Update the todo plan and goal assessments from the evidence gathered so far. Correct anything stale or overstated, then continue the work. Do not reply or wait for the user.";
const PRE_BUDGET_TODO_LONG_SESSION_REVIEW_MESSAGE: &str = "[automated todo assessment review - not a user message] Re-read the original request and reconsider the current todo plan and every goal assessment using the evidence gathered during the work so far. Correct anything stale or overstated, including intent understanding, feedback-loop relevance and coverage, autonomy, difficulty, delivery, confidence, iteration maturity, and stopping evidence. Do not reply conversationally or wait for the user. Continue the work after saving an honest updated assessment.";

/// Mid-turn nudge for sessions that keep working without ever opening a todo
/// plan. Some models (notably Claude) rarely reach for the todo tool unprompted.
pub const TODO_ADOPTION_NUDGE_MESSAGE: &str = "[auto] This session has no todo plan yet. Use the todo tool now to record the user's intent and a plan, then keep it current as you continue the work. Do not reply or wait for the user.";

/// A prompt to reassess the remaining work, not an instruction to spawn.
pub const SWARM_PARALLELISM_NUDGE_MESSAGE: &str = "[auto] Can any remaining work run in parallel? If it would save time, balance independent tasks between yourself and swarm workers. Avoid duplicating work and keep dependent steps sequential.";

/// Tool calls a session may make before the todo adoption nudge fires.
pub const TODO_ADOPTION_NUDGE_AFTER_TOOL_CALLS: usize = 3;

/// Whether to nudge the model to start a todo plan: the session has more than
/// [`TODO_ADOPTION_NUDGE_AFTER_TOOL_CALLS`] tool calls, has never called the
/// todo tool, has no stored todos, and has not been nudged already.
pub fn todo_adoption_nudge_due<'a>(
    tool_call_names: impl IntoIterator<Item = &'a str>,
    has_todos: bool,
    already_nudged: bool,
) -> bool {
    if has_todos || already_nudged {
        return false;
    }
    let mut count = 0usize;
    for name in tool_call_names {
        if name == "todo" {
            return false;
        }
        count += 1;
    }
    count > TODO_ADOPTION_NUDGE_AFTER_TOOL_CALLS
}

/// Static quality-gate instructions should stay short enough to be read as a
/// nudge, not a replacement system prompt. Dynamic todo/goal details are added
/// separately and have their own list-size limits.
pub const TODO_QUALITY_GATE_MAX_APPROX_TOKENS: usize = 64;

/// Pre-plan-intent-rewrite alignment continuation. Kept only so persisted
/// transcripts still classify it as a synthetic gate message, not a user turn.
const LEGACY_TODO_ALIGNMENT_CONTINUATION_MESSAGE: &str = "Your alignment score is not high enough. Build a requirement inventory from the user's request, including outcomes, deliverables, constraints, prohibited actions, integration paths, edge cases, and necessary follow-through. Revise the plan and its stated user intention to represent every material item. Then map each item to an explicit observation or check in a feedback loop. Generic instructions to run tests, verify, or review count only for requirements those checks actually enforce; add separate checks for non-testable requirements. Reassess the weaker link before continuing the task.";

/// Model-facing continuation for the private intent-understanding check.
pub const TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE: &str = "[auto] Understand the user's intent better. Try to avoid asking the user. Make sure the todo is up to date.";
const PRE_COMPACT_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE: &str = "Understand the user's intent better. Try to avoid asking the user. Make sure the todo is up to date.";

/// Previous verbose wording, retained so persisted sessions still classify it
/// as a hidden quality-gate message after the concise rewrite.
const PRE_CONCISE_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE: &str = "Your understanding of the user's intent is not high enough. Re-read the request and think harder about what the user actually wants and left implicit, using the conversation and codebase as evidence. Form a requirement inventory covering outcomes, deliverables, constraints, prohibited actions, integration paths, edge cases, and necessary follow-through, and check the plan represents every material item. Do not ask the user; resolve the ambiguity yourself, then update the plan's user intention and understands_user_intent.";
const PRE_TODO_REMINDER_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE: &str =
    "Understand the user's intent better. Try to avoid asking the user.";

/// Model-facing continuation for the private closed-feedback-loop check. Names
/// the assessment category without disclosing the score or threshold.
pub const TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE: &str = "[auto] Your feedback loop isn't good enough. Think about what feedback loops you need. Make sure the todo is up to date.";
const PRE_COMPACT_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE: &str = "Improve the goal's feedback loop. Name a concrete check for each requirement and what result will show it passed. Update the todo, then continue the work.";
const PRE_TODO_REMINDER_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE: &str = "Improve the goal's feedback loop. Name a concrete check for each requirement and what result will show it passed. Update the goal, then continue the work.";
const PRE_BUDGET_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE: &str = "Your feedback loop is not closed. First, improve the goal's objective and name the observation that reports back on each requirement, so progress can be measured across iterations. Generic phrases such as run tests, verify, or review count only for requirements those named checks demonstrably enforce; add separate explicit checks for non-testable requirements. Then call the todo tool again with the revised goal before continuing the task. The goal is to create a strong feedback loop you can iterate against.";

/// Pre-rename ("hill-climbability") version of the closed-feedback-loop
/// continuation. Kept only so persisted transcripts still classify it as a
/// synthetic gate message rather than a user turn.
const LEGACY_TODO_HILL_CLIMBABILITY_CONTINUATION_MESSAGE: &str = "Your hill-climbability is not high enough. First, improve the goal's objective and feedback loop so progress can be measured across iterations. Then call the todo tool again with the revised goal before continuing the task. The goal is to create a strong feedback loop you can iterate against.";

/// Model-facing continuation for the private end-to-end ownership check. It
/// asks for more work without revealing that an evaluator triggered it.
pub const TODO_OWNERSHIP_CONTINUATION_MESSAGE: &str =
    "[auto] Continue the work below. Keep the todo up to date; do not reply or wait for the user.";
const PRE_COMPACT_TODO_OWNERSHIP_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] Continue the work below. Keep the todo up to date; do not reply or wait for the user.";

/// Legacy ownership-gate wording (pre delivery_state rename). Kept only so
/// persisted transcripts still classify it as a synthetic gate message.
const LEGACY_TODO_OWNERSHIP_CONTINUATION_MESSAGE: &str = "[automated todo completion gate - not a user message] Your end-to-end ownership is not high enough to finish this goal.";

/// Model-facing continuation for private completion-confidence checks.
pub const TODO_COMPLETION_CONTINUATION_MESSAGE: &str = "[auto] Do more validation on the work below. Keep the todo up to date; do not reply or wait for the user.";
const PRE_COMPACT_TODO_COMPLETION_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] Do more validation on the work below. Keep the todo up to date; do not reply or wait for the user.";

/// Model-facing continuation identifying the items whose confidence jumped and
/// asking for one explicit double-check without exposing scores or thresholds.
pub const TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE: &str = "[auto] You had a confidence jump in the items below. Double-check that these are correct. Keep the todo up to date; do not reply or wait for the user.";
const PRE_COMPACT_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] You had a confidence jump in the items below. Double-check that these are correct. Keep the todo up to date; do not reply or wait for the user.";

/// Final synthetic turn after no more automatic checks are needed. Gate
/// continuations tell the model not to reply, so without this handoff a cycle
/// can end on a bare tool call or an internal-looking validation response.
pub const TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE: &str = "[auto] Clean up only your task's disposable artifacts, preserving KEEP-marked evidence, user data and other agents' work. Then give a concise final response with any limitations or blockers. Do not call the todo tool or do other work.";
const PRE_CLEANUP_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE: &str = "[auto] Give the user a concise final response now, including any remaining limitations or blockers. Do not call the todo tool or do more work.";
const PRE_NARROWED_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE: &str = "[auto] Quality checks passed. Give the user a concise final response now. Do not call the todo tool or do more work.";
const PRE_COMPACT_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] Quality checks passed. Give the user a concise final response now. Do not call the todo tool or do more work.";
const PRE_BUDGET_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] All work and quality checks are complete. Give the user the final response now. Default to fewer than 5 lines unless the user's request requires more detail. Summarize the outcome clearly; do not call the todo tool or perform more work.";

/// Header for the turn-end digest of unresolved quality-check points.
///
/// Deliberately framed as "double-check these" rather than as a refusal: by
/// turn end the work is done, so the useful action is verification, not
/// replanning. Names categories without disclosing scores or thresholds.
pub const TODO_GATE_DIGEST_PREFIX: &str = "[auto] Before you treat this turn as finished, double-check the weak points it surfaced. Keep the todo up to date. Do not reply or wait for the user.";
const PRE_COMPACT_TODO_GATE_DIGEST_PREFIX: &str = "Before you treat this turn as finished, double-check the weak points it surfaced. Keep the todo up to date. Do not reply or wait for the user.";
const LABELED_TODO_GATE_DIGEST_PREFIX: &str = "[automated todo quality review - not a user message] Before you treat this turn as finished, double-check the weak points it surfaced. Do not reply conversationally or wait for the user.";

const LEGACY_TODO_CONFIDENCE_SUMMARY_PREFIX: &str = "All todos are done. Todo confidence summary:";
/// Pre-gate-rewrite texts (before the "[automated todo completion gate" prefix)
/// still exist in persisted transcripts; keep detecting them so reload/resume
/// does not re-render them as user prompts.
const LEGACY_TODO_COMPLETION_CONTINUATION_MESSAGE: &str =
    "Your completion confidence is missing or not high enough.";
const LEGACY_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE: &str =
    "Your completion confidence rose too sharply to count as independently validated.";
/// Wording used immediately before the evidence-backed framing. Persisted
/// sessions can still contain it and must keep treating it as a hidden gate.
const PRE_EVIDENCE_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE: &str = "[automated follow-up - not a user message] Independently recheck the work below. Keep the todo up to date; do not reply or wait for the user.";

/// Follow-up naming exactly the given completed todos as needing validation.
pub fn build_todo_validation_continuation_message(targets: &[&TodoItem]) -> String {
    let mut message = String::from(TODO_COMPLETION_CONTINUATION_MESSAGE);
    append_named_todos(&mut message, "Validate further:", targets);
    message
}

/// Build the synthetic auto-poke continuation prompt sent when the model
/// stops with incomplete todos. Kept here so every producer (TUI auto-poke,
/// `jcode run` auto-poke) and the transcript renderer agree on the exact text.
pub fn build_auto_poke_message(incomplete_count: usize) -> String {
    wrap_auto_poke_reminder(&auto_poke_body(incomplete_count))
}

fn auto_poke_body(incomplete_count: usize) -> String {
    format!(
        "You have {} incomplete todo{}. {AUTO_POKE_CONTINUE} {AUTO_POKE_GUIDANCE}",
        incomplete_count,
        if incomplete_count == 1 { "" } else { "s" },
    )
}

/// Asks for real progress: an earlier "or update the todo tool" let a todo
/// edit alone count as an answer.
const AUTO_POKE_CONTINUE: &str = "Keep working on them.";
const AUTO_POKE_GUIDANCE: &str = "Don't wait for a user reply or ask again for permission you already have. Continue all authorized work. This reminder is not approval. If only a step requiring explicit approval remains, state what you need once and stop.";
const LEGACY_AUTO_POKE_CONTINUE: &str = "update the todo tool.";

const SYSTEM_REMINDER_OPEN: &str = "<system-reminder>";
const SYSTEM_REMINDER_CLOSE: &str = "</system-reminder>";
/// Tells the model the poke is automated, so it continues the task instead of
/// replying to it as if the user had typed it.
pub const AUTO_POKE_AUTOMATED_NOTE: &str =
    "Automated continuation from Jcode, not a message from the user.";

/// The poke is persisted as a user-role turn, so tag it as a system reminder.
pub(crate) fn wrap_auto_poke_reminder(body: &str) -> String {
    format!("{SYSTEM_REMINDER_OPEN}\n{AUTO_POKE_AUTOMATED_NOTE}\n{body}\n{SYSTEM_REMINDER_CLOSE}")
}

/// Inner poke text for both tagged and legacy untagged transcripts.
pub fn unwrap_auto_poke_reminder(message: &str) -> &str {
    let trimmed = message.trim();
    let Some(inner) = trimmed
        .strip_prefix(SYSTEM_REMINDER_OPEN)
        .and_then(|rest| rest.strip_suffix(SYSTEM_REMINDER_CLOSE))
    else {
        return trimmed;
    };
    let inner = inner.trim();
    inner
        .strip_prefix(AUTO_POKE_AUTOMATED_NOTE)
        .map_or(inner, str::trim_start)
}

/// Name the actionable subset so a model is not nudged to work on other todos
/// whose background dependencies are still running. Keep the historical prefix
/// for transcript classification and cap labels like the other gate prompts.
pub fn build_actionable_poke_message(actionable: &[TodoItem]) -> String {
    build_actionable_poke_message_with_notes(actionable, &[])
}

/// Poke with harness-computed notes (plan balance, sync wait) inside the same
/// system reminder.
pub fn build_actionable_poke_message_with_notes(
    actionable: &[TodoItem],
    notes: &[String],
) -> String {
    let mut message = auto_poke_body(actionable.len());
    message.push_str("\nActionable todos:");
    // In-progress work first, so the model resumes what it already started.
    let mut ordered: Vec<&TodoItem> = actionable.iter().collect();
    ordered.sort_by_key(|todo| todo.status != "in_progress");
    for todo in ordered.into_iter().take(GATE_NAMED_TODO_LIMIT) {
        // Names are the public lookup key. Keep the full, escaped name rather
        // than an internal ID or a truncated label the model cannot reference.
        if todo.waiting_on.is_empty() {
            message.push_str(&format!("\n- {}", serde_json::json!(todo.content)));
        } else {
            message.push_str(&format!(
                "\n- {} (waiting_on: {}, no longer running)",
                serde_json::json!(todo.content),
                todo.waiting_on.join(", ")
            ));
        }
    }
    if actionable.len() > GATE_NAMED_TODO_LIMIT {
        message.push_str(&format!(
            "\n- {} more actionable todos",
            actionable.len() - GATE_NAMED_TODO_LIMIT
        ));
    }
    for note in notes {
        message.push('\n');
        message.push_str(note);
    }
    wrap_auto_poke_reminder(&message)
}

/// Longest list of named todos a gate continuation will spell out, so a big
/// plan cannot turn one nudge into a wall of text.
const GATE_NAMED_TODO_LIMIT: usize = 6;

fn quoted_todo_label(todo: &TodoItem) -> String {
    let content = todo.content.trim();
    let label: String = if content.chars().count() > 80 {
        format!("{}…", content.chars().take(79).collect::<String>())
    } else {
        content.to_string()
    };
    format!("\"{}\"", label)
}

fn append_named_todos(message: &mut String, lead: &str, todos: &[&TodoItem]) {
    if todos.is_empty() {
        return;
    }
    message.push_str("\n- ");
    message.push_str(lead);
    message.push(' ');
    let named: Vec<String> = todos
        .iter()
        .take(GATE_NAMED_TODO_LIMIT)
        .map(|todo| quoted_todo_label(todo))
        .collect();
    message.push_str(&named.join(", "));
    if todos.len() > named.len() {
        message.push_str(&format!(" (and {} more)", todos.len() - named.len()));
    }
    message.push('.');
}

/// Follow-up naming exactly which completed todos need more validation, without
/// exposing evaluator language, scores, thresholds, or the internal reason.
pub fn build_todo_completion_continuation_message(todos: &[TodoItem]) -> String {
    let completed: Vec<&TodoItem> = todos
        .iter()
        .filter(|todo| todo.status == "completed")
        .collect();
    let missing: Vec<&TodoItem> = completed
        .iter()
        .copied()
        .filter(|todo| todo.completion_confidence.is_none())
        .collect();
    let weak: Vec<&TodoItem> = completed
        .iter()
        .copied()
        .filter(|todo| {
            todo.completion_confidence
                .is_some_and(|state| !completion_confidence_passes(Some(state)))
        })
        .collect();

    let mut message = String::from(TODO_COMPLETION_CONTINUATION_MESSAGE);
    let needs_validation: Vec<&TodoItem> = completed
        .iter()
        .copied()
        .filter(|todo| missing.contains(todo) || weak.contains(todo))
        .collect();
    let targets = if needs_validation.is_empty() {
        &completed
    } else {
        &needs_validation
    };
    append_named_todos(&mut message, "Validate further:", targets);
    message
}

/// Spike-gate continuation naming the completed todos whose confidence jumped,
/// so the double-check targets those items.
pub fn build_todo_confidence_spike_continuation_message(todos: &[TodoItem]) -> String {
    let spiked = spike_completed_todos(todos);
    let mut message = String::from(TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE);
    append_named_todos(&mut message, "Confidence jumped:", &spiked);
    message
}

/// True when `message` is a synthetic auto-poke continuation (the
/// incomplete-todos poke or the todo confidence summary) rather than a real
/// user prompt.
///
/// These are persisted as `Role::User` so the model treats them as a normal
/// continuation turn, but they are not something the user typed. The live UI
/// hides them (showing an "Auto-poking..." notice instead), and the session
/// renderer uses this to avoid re-rendering them as user prompts on
/// reload/resume/remote attach.
pub fn is_auto_poke_message(message: &str) -> bool {
    let trimmed = unwrap_auto_poke_reminder(message);
    let Some(first_line) = trimmed.lines().next() else {
        return false;
    };
    (trimmed.starts_with("You have ")
        && first_line.contains(" incomplete todo")
        && (first_line
            .strip_suffix(AUTO_POKE_GUIDANCE)
            .unwrap_or(first_line)
            .trim_end()
            .ends_with(AUTO_POKE_CONTINUE)
            || first_line.ends_with(LEGACY_AUTO_POKE_CONTINUE))
        && (trimmed == first_line
            || trimmed[first_line.len()..].starts_with("\nActionable todos:")))
        || trimmed.starts_with(directions::REVIEW_PREFIX)
        || trimmed.starts_with(TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_TODO_REMINDER_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_HILL_CLIMBABILITY_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_ALIGNMENT_CONTINUATION_MESSAGE)
        || trimmed.starts_with(TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_TODO_REMINDER_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_CONCISE_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(TODO_OWNERSHIP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_OWNERSHIP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_OWNERSHIP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_CLEANUP_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_NARROWED_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_EVIDENCE_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_CONFIDENCE_SUMMARY_PREFIX)
        || trimmed.starts_with(TODO_GATE_DIGEST_PREFIX)
        || trimmed.starts_with(PRE_COMPACT_TODO_GATE_DIGEST_PREFIX)
        || trimmed.starts_with(LABELED_TODO_GATE_DIGEST_PREFIX)
        || trimmed.starts_with(TODO_LONG_SESSION_REVIEW_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_LONG_SESSION_REVIEW_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_LONG_SESSION_REVIEW_MESSAGE)
        || trimmed.starts_with(TODO_ADOPTION_NUDGE_MESSAGE)
        || trimmed.starts_with(SWARM_PARALLELISM_NUDGE_MESSAGE)
}

/// Short, user-facing stand-in for a synthetic auto-poke/gate continuation.
///
/// The continuations themselves are written for the model and name specific
/// todos and required fields. Showing that wall of instructions in the
/// transcript (on reload/resume, where the live short notice is gone) buries the
/// conversation, so the UI renders this one-liner instead.
pub fn auto_poke_display_summary(message: &str) -> Option<&'static str> {
    let trimmed = unwrap_auto_poke_reminder(message);
    if !is_auto_poke_message(trimmed) {
        return None;
    }
    if trimmed.starts_with(directions::REVIEW_PREFIX) {
        return Some(directions::REVIEW_NOTICE);
    }
    if trimmed.starts_with("You have ") && trimmed.contains("\nActionable todos:") {
        return Some("Auto-poking: incomplete todos...");
    }
    if trimmed.starts_with(TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_EVIDENCE_TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
    {
        return Some("🔍 Double-checking confidence jumps...");
    }
    if trimmed.starts_with(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_CLEANUP_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_NARROWED_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE)
    {
        return Some("✅ Preparing the final response...");
    }
    if trimmed.starts_with(TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_COMPLETION_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_CONFIDENCE_SUMMARY_PREFIX)
    {
        return Some("🔍 Double-checking confidence for you...");
    }
    if trimmed.starts_with(TODO_GATE_DIGEST_PREFIX)
        || trimmed.starts_with(PRE_COMPACT_TODO_GATE_DIGEST_PREFIX)
        || trimmed.starts_with(LABELED_TODO_GATE_DIGEST_PREFIX)
    {
        return Some("🔍 Reviewing the weak points of this turn for you...");
    }
    if trimmed.starts_with(TODO_LONG_SESSION_REVIEW_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_LONG_SESSION_REVIEW_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_LONG_SESSION_REVIEW_MESSAGE)
    {
        return Some("🔍 Rechecking the plan and assessments after extended work...");
    }
    if trimmed.starts_with(TODO_ADOPTION_NUDGE_MESSAGE) {
        return Some("📝 Todo reminder: asked the agent to start a plan");
    }
    if trimmed.starts_with(SWARM_PARALLELISM_NUDGE_MESSAGE) {
        return Some("Swarm reminder: can workers tackle some tasks in parallel?");
    }
    if trimmed.starts_with(TODO_OWNERSHIP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_OWNERSHIP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_OWNERSHIP_CONTINUATION_MESSAGE)
    {
        return Some("🔍 Checking the delivery state of the finished work...");
    }
    if trimmed.starts_with(TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_TODO_REMINDER_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_CONCISE_TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE)
    {
        return Some("🔍 Re-checking the request was understood...");
    }
    if trimmed.starts_with(TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_COMPACT_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_TODO_REMINDER_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(PRE_BUDGET_TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_HILL_CLIMBABILITY_CONTINUATION_MESSAGE)
        || trimmed.starts_with(LEGACY_TODO_ALIGNMENT_CONTINUATION_MESSAGE)
    {
        return Some("🔍 Asking for a stronger way to verify this work...");
    }
    // Incomplete-todos poke: the count is genuinely useful, and it is already
    // short, so it keeps its own text.
    None
}

#[cfg(test)]
mod tests;
