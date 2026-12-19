// Purpose: Parse /poke, arm or disarm auto-poke, build incomplete-todo poke messages and summarize todo completion confidence.
// Invariants: Disarming clears queued pokes and stops default-on re-arming, and stale incomplete-todo pokes are dropped once no actionable todo remains.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands/poke.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/poke/todos.rs
// ├── crates/jcode-tui/src/tui/app/commands_auto_poke_errors.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// └── external: std [runtime]
use super::*;

mod todos;
pub(in crate::tui::app) use todos::{
    build_poke_message, incomplete_poke_todos, is_incomplete_poke_todo, poke_todos,
};

const POKE_OFF_UI_HINT: &str = "/poke off to stop.";

const TODO_COMPLETION_CONTINUATION_MESSAGE: &str =
    crate::todo::TODO_COMPLETION_CONTINUATION_MESSAGE;
const TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE: &str =
    crate::todo::TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::tui::app) struct TodoConfidenceSummary {
    pub completion_average: Option<crate::todo::ConfidenceState>,
    pub completion_confidence_needs_validation: bool,
    pub confidence_spike_detected: bool,
    pub needs_more_work: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::tui::app) enum PokeCommand {
    Trigger,
    On,
    Off,
    Status,
}

pub(in crate::tui::app) enum PokeActivation {
    EnabledNoIncomplete,
    Queued,
    SendNow {
        incomplete_count: usize,
        poke_msg: String,
    },
}

pub(in crate::tui::app) fn parse_poke_command(
    trimmed: &str,
) -> Option<Result<PokeCommand, String>> {
    match trimmed {
        "/poke" => Some(Ok(PokeCommand::Trigger)),
        "/poke on" => Some(Ok(PokeCommand::On)),
        "/poke off" => Some(Ok(PokeCommand::Off)),
        "/poke status" => Some(Ok(PokeCommand::Status)),
        _ if trimmed.starts_with("/poke ") => Some(Err("Usage: /poke [on|off|status]".to_string())),
        _ => None,
    }
}

pub(in crate::tui::app) fn is_poke_message(message: &str) -> bool {
    crate::todo::is_auto_poke_message(message)
}

pub(in crate::tui::app) fn is_todo_confidence_summary_message(message: &str) -> bool {
    message.starts_with(TODO_COMPLETION_CONTINUATION_MESSAGE)
        || message.starts_with(TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE)
        || message.starts_with("All todos are done. Todo confidence summary:")
}

fn is_incomplete_todo_poke(message: &str) -> bool {
    let trimmed = crate::todo::unwrap_auto_poke_reminder(message);
    trimmed.starts_with("You have ")
        && trimmed
            .lines()
            .next()
            .is_some_and(|line| line.contains(" incomplete todo"))
        && is_poke_message(trimmed)
}

/// An incomplete-todo poke can linger in the queue (for example re-queued
/// after a server busy rejection) while the model finishes every todo.
/// Sending it afterwards nags about finished work, so drop it at dispatch.
pub(in crate::tui::app) fn drop_stale_incomplete_todo_pokes(app: &App, messages: &mut Vec<String>) {
    if !messages.iter().any(|m| is_incomplete_todo_poke(m)) {
        return;
    }
    let actionable: Vec<_> = incomplete_poke_todos(app)
        .into_iter()
        .filter(|todo| !app.todo_is_paused_for_auto_followup(todo))
        .collect();
    messages.retain_mut(|message| {
        if !is_incomplete_todo_poke(message) {
            return true;
        }
        if actionable.is_empty() {
            return false;
        }
        *message = build_poke_message(&actionable);
        true
    });
}

pub(in crate::tui::app) fn queued_messages_are_only_pokes(messages: &[String]) -> bool {
    !messages.is_empty() && messages.iter().all(|message| is_poke_message(message))
}

pub(in crate::tui::app) fn clear_queued_poke_messages(app: &mut App) -> usize {
    let before_queued = app.queued_messages.len();
    app.queued_messages
        .retain(|message| !is_poke_message(message));
    let before_hidden = app.hidden_queued_system_messages.len();
    app.hidden_queued_system_messages
        .retain(|message| !is_todo_confidence_summary_message(message));
    let removed = before_queued.saturating_sub(app.queued_messages.len())
        + before_hidden.saturating_sub(app.hidden_queued_system_messages.len());
    if removed > 0 && !app.has_queued_followups() {
        app.pending_queued_dispatch = false;
    }
    removed
}

pub(in crate::tui::app) fn disable_auto_poke(app: &mut App) -> usize {
    let cleared = clear_queued_poke_messages(app);
    app.auto_poke_incomplete_todos = false;
    // Disarming is explicit (/poke off) or a circuit breaker; either way it must
    // stick for the rest of the session instead of being re-armed by the
    // default-on re-arm in `schedule_auto_poke_followup_if_needed`.
    app.auto_poke_default_on = false;
    app.todo_confidence_spike_challenged = false;
    app.todo_completion_gate_attempts = 0;
    app.last_auto_poke_fingerprint = None;
    app.auto_poke_attempts = 0;
    app.last_todo_ownership_fingerprint = None;
    app.todo_gate_digest_delivered = false;
    cleared
}
/// Whether `error` says the provider is temporarily overloaded or failing on
/// its side: HTTP 5xx (including the non-standard 529 "overloaded"), or the
/// wording providers use for a busy period ("heavy usage", "try again in a
/// moment"). The provider answered, so this is not a network problem, but
/// waiting and resending the same turn usually works.
///
/// Permanent failures are never an overload, even when their body happens
/// to use overload wording (a 404 model-not-found saying "temporarily
/// unavailable"): the statuses the provider runtime refuses to retry
/// (400, 401, 402, 403, 404, 405, 406, 422) and model/endpoint mismatches are
/// rejected before the wording is checked. The server's resume of headless
/// turns shares [`jcode_provider_core::is_provider_overload_message`].
pub(in crate::tui::app) fn is_provider_overload_error(error: &str) -> bool {
    !is_fatal_model_endpoint_error(error)
        && jcode_provider_core::is_provider_overload_message(error)
}

pub(in crate::tui::app) fn stop_auto_poke_for_non_retryable_error(
    app: &mut App,
    error: &str,
) -> bool {
    if !app.auto_poke_incomplete_todos || !is_non_retryable_auto_poke_error(error) {
        return false;
    }

    let cleared = disable_auto_poke(app);
    app.rate_limit_pending_message = None;
    app.rate_limit_reset = None;
    app.push_display_message(DisplayMessage::system(format!(
        "🛑 The last request failed in a way that retrying won't fix, so we stopped poking.{} Fix the request or session, then /poke to resume.",
        if cleared == 0 {
            String::new()
        } else {
            format!(
                " Cleared {} queued poke follow-up{}.",
                cleared,
                if cleared == 1 { "" } else { "s" }
            )
        }
    )));
    app.set_status_notice("Poke stopped: this error won't fix itself");
    true
}

pub(in crate::tui::app) fn poke_disabled_message(cleared: usize) -> String {
    format!(
        "Auto-poke disabled.{}",
        if cleared == 0 {
            String::new()
        } else {
            format!(
                " Cleared {} queued poke follow-up{}.",
                cleared,
                if cleared == 1 { "" } else { "s" }
            )
        }
    )
}

pub(in crate::tui::app) fn poke_enabled_without_incomplete_message() -> String {
    "Auto-poke enabled. Nothing unfinished right now; we'll poke the agent if it stops with todos left.".to_string()
}

pub(in crate::tui::app) fn poke_queued_display_message() -> String {
    format!(
        "👉 Poke queued. We'll re-check for unfinished todos after this turn. {}",
        POKE_OFF_UI_HINT
    )
}

pub(in crate::tui::app) fn poke_triggered_display_message(incomplete_count: usize) -> String {
    format!(
        "👉 {} incomplete todo{}. We poked the agent. {}",
        incomplete_count,
        if incomplete_count == 1 { "" } else { "s" },
        POKE_OFF_UI_HINT,
    )
}

pub(in crate::tui::app) fn activate_auto_poke(app: &mut App) -> PokeActivation {
    let incomplete = incomplete_poke_todos(app);
    app.auto_poke_incomplete_todos = true;
    // Explicitly turning poke on also restores default-on re-arming.
    app.auto_poke_default_on = true;
    app.todo_confidence_spike_challenged = false;
    app.todo_completion_gate_attempts = 0;
    app.last_auto_poke_fingerprint = None;
    app.auto_poke_attempts = 0;
    app.last_todo_ownership_fingerprint = None;
    // Re-arming starts a fresh review cycle, so the deferred quality digest is
    // eligible to be delivered again for the upcoming work.
    app.todo_gate_digest_delivered = false;
    // Re-arming is an explicit user action: give the guardrail circuit
    // breaker its full budget again (the user likely rephrased the task).
    app.consecutive_guardrail_stops = 0;
    app.turn_guardrail_stopped = false;
    app.set_status_notice("Poke: ON");

    if incomplete.is_empty() {
        return PokeActivation::EnabledNoIncomplete;
    }

    if app.is_processing {
        app.set_status_notice("Poke queued after current turn");
        PokeActivation::Queued
    } else {
        let incomplete_count = incomplete.len();
        let poke_msg = build_poke_message(&incomplete);
        PokeActivation::SendNow {
            incomplete_count,
            poke_msg,
        }
    }
}

pub(in crate::tui::app) fn activate_auto_poke_local(app: &mut App) {
    match activate_auto_poke(app) {
        PokeActivation::EnabledNoIncomplete => {
            app.push_display_message(DisplayMessage::system(
                poke_enabled_without_incomplete_message(),
            ));
        }
        PokeActivation::Queued => {
            app.push_display_message(DisplayMessage::system(poke_queued_display_message()));
        }
        PokeActivation::SendNow {
            incomplete_count,
            poke_msg,
        } => {
            app.push_display_message(DisplayMessage::system(poke_triggered_display_message(
                incomplete_count,
            )));

            app.add_provider_message(Message::user(&poke_msg));
            app.session.add_message(
                Role::User,
                vec![ContentBlock::Text {
                    text: poke_msg,
                    cache_control: None,
                }],
            );
            if app.session.save().is_err() {
                crate::logging::warn("Could not save session changes");
            }

            app.is_processing = true;
            app.status = ProcessingStatus::Sending;
            app.clear_streaming_render_state();
            app.stream_buffer.clear();
            app.thought_line_inserted = false;
            app.thinking_prefix_emitted = false;
            app.thinking_buffer.clear();
            app.streaming_tool_calls.clear();
            app.batch_progress = None;
            app.streaming.streaming_input_tokens = 0;
            app.streaming.streaming_output_tokens = 0;
            app.streaming.streaming_cache_read_tokens = None;
            app.streaming.streaming_cache_creation_tokens = None;
            app.kv_cache.current_api_usage_recorded = false;
            app.upstream_provider = None;
            app.status_detail = None;
            app.streaming.streaming_tps_start = None;
            app.streaming.streaming_tps_elapsed = std::time::Duration::ZERO;
            app.streaming.streaming_tps_collect_output = false;
            app.streaming.streaming_total_output_tokens = 0;
            app.streaming.streaming_tps_observed_output_tokens = 0;
            app.streaming.streaming_tps_observed_elapsed = std::time::Duration::ZERO;
            app.processing_started = Some(Instant::now());
            app.visible_turn_started = Some(Instant::now());
            app.pending_turn = true;
        }
    }
}

pub(in crate::tui::app) fn toggle_auto_poke_hotkey_local(app: &mut App) {
    if app.auto_poke_incomplete_todos {
        let cleared = disable_auto_poke(app);
        app.set_status_notice("Poke: OFF");
        app.push_display_message(DisplayMessage::system(poke_disabled_message(cleared)));
    } else {
        activate_auto_poke_local(app);
    }
}

pub(in crate::tui::app) fn poke_status_message(app: &App) -> String {
    let incomplete = incomplete_poke_todos(app);
    let queued_followup = app
        .queued_messages
        .iter()
        .any(|message| is_poke_message(message))
        || app
            .hidden_queued_system_messages
            .iter()
            .any(|message| is_todo_confidence_summary_message(message));
    let mut message = format!(
        "Auto-poke: {}. {} incomplete todo{}.",
        if app.auto_poke_incomplete_todos {
            "ON"
        } else {
            "OFF"
        },
        incomplete.len(),
        if incomplete.len() == 1 { "" } else { "s" }
    );
    if queued_followup {
        message.push_str(" A follow-up poke is queued.");
    }
    if app.is_processing {
        message.push_str(" A turn is currently running.");
    }
    message
}

fn todo_confidence_weight(priority: &str) -> u32 {
    match priority {
        "high" => 3,
        "medium" => 2,
        _ => 1,
    }
}

fn weighted_confidence_average(
    scores: impl IntoIterator<Item = (crate::todo::ConfidenceState, u32)>,
) -> Option<crate::todo::ConfidenceState> {
    let mut weighted_sum = 0u32;
    let mut total_weight = 0u32;
    for (state, weight) in scores {
        weighted_sum += u32::from(state.level()) * weight;
        total_weight += weight;
    }
    if total_weight == 0 {
        None
    } else {
        Some(crate::todo::ConfidenceState::from_level(
            ((weighted_sum + total_weight / 2) / total_weight) as u8,
        ))
    }
}

pub(in crate::tui::app) fn todo_confidence_summary(
    todos: &[crate::todo::TodoItem],
) -> TodoConfidenceSummary {
    let completed: Vec<&crate::todo::TodoItem> = todos
        .iter()
        .filter(|todo| todo.status == "completed")
        .collect();
    let completion_states: Vec<(&crate::todo::TodoItem, crate::todo::ConfidenceState, u32)> =
        completed
            .iter()
            .filter_map(|todo| {
                todo.completion_confidence
                    .map(|state| (*todo, state, todo_confidence_weight(&todo.priority)))
            })
            .collect();
    let completion_average = weighted_confidence_average(
        completion_states
            .iter()
            .map(|(_, state, weight)| (*state, *weight)),
    );
    let missing_completion_confidence = completed
        .iter()
        .filter(|todo| todo.completion_confidence.is_none())
        .count();
    let below_threshold_count = completion_states
        .iter()
        .filter(|(_, state, _)| !crate::todo::completion_confidence_passes(Some(*state)))
        .count();
    let completion_confidence_needs_validation = completion_average.is_none()
        || missing_completion_confidence > 0
        || below_threshold_count > 0;
    let confidence_spike_detected = !crate::todo::spike_completed_todos(todos).is_empty();
    let needs_more_work = completion_confidence_needs_validation || confidence_spike_detected;

    TodoConfidenceSummary {
        completion_average,
        completion_confidence_needs_validation,
        confidence_spike_detected,
        needs_more_work,
    }
}
