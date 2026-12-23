// Purpose: Aggregate command families, feature usage, tool latency, todo gates and successful side effects.
// Invariants: Update matching turn and session counters and emit success milestones only on successful execution.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/tools.rs
// ├── crates/jcode-app-core/src/tool/todo/execution.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests/activity.rs
// └── crates/jcode-telemetry-core/src/tests/todos.rs
use super::*;

pub(super) fn increment_tool_category(state: &mut SessionTelemetry, category: ToolCategory) {
    match category {
        ToolCategory::ReadSearch => state.tool_cat_read_search += 1,
        ToolCategory::Write => state.tool_cat_write += 1,
        ToolCategory::Shell => state.tool_cat_shell += 1,
        ToolCategory::Web => state.tool_cat_web += 1,
        ToolCategory::Memory => state.tool_cat_memory += 1,
        ToolCategory::Subagent => state.tool_cat_subagent += 1,
        ToolCategory::Swarm => state.tool_cat_swarm += 1,
        ToolCategory::Email => state.tool_cat_email += 1,
        ToolCategory::SidePanel => state.tool_cat_side_panel += 1,
        ToolCategory::Goal => state.tool_cat_goal += 1,
        ToolCategory::Todo => {
            state.tool_cat_todo += 1;
            state.todo.todo_updates = state.todo.todo_updates.saturating_add(1);
        }
        ToolCategory::Mcp => state.tool_cat_mcp += 1,
        ToolCategory::Other => state.tool_cat_other += 1,
    }
}

fn increment_turn_tool_category(state: &mut TurnTelemetry, category: ToolCategory) {
    match category {
        ToolCategory::ReadSearch => state.tool_cat_read_search += 1,
        ToolCategory::Write => state.tool_cat_write += 1,
        ToolCategory::Shell => state.tool_cat_shell += 1,
        ToolCategory::Web => state.tool_cat_web += 1,
        ToolCategory::Memory => state.tool_cat_memory += 1,
        ToolCategory::Subagent => state.tool_cat_subagent += 1,
        ToolCategory::Swarm => state.tool_cat_swarm += 1,
        ToolCategory::Email => state.tool_cat_email += 1,
        ToolCategory::SidePanel => state.tool_cat_side_panel += 1,
        ToolCategory::Goal => state.tool_cat_goal += 1,
        ToolCategory::Todo => state.tool_cat_todo += 1,
        ToolCategory::Mcp => state.tool_cat_mcp += 1,
        ToolCategory::Other => state.tool_cat_other += 1,
    }
}

fn mark_command_family_usage(state: &mut SessionTelemetry, command: &str) {
    let family = command
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_start_matches('/');
    match family {
        "login" | "auth" => state.command_login_used = true,
        "model" => state.command_model_used = true,
        "usage" => state.command_usage_used = true,
        "resume" | "session" | "back" | "catchup" => state.command_resume_used = true,
        "memory" => state.command_memory_used = true,
        "swarm" | "agents" => state.command_swarm_used = true,
        "goal" | "goals" => state.command_goal_used = true,
        "selfdev" | "dev" => state.command_selfdev_used = true,
        "feedback" => state.command_feedback_used = true,
        _ => state.command_other_used = true,
    }
}

fn mark_tool_feature_usage(state: &mut SessionTelemetry, name: &str, input: &Value) {
    let category = classify_tool_category(name);
    increment_tool_category(state, category);
    if let Some(turn) = state.current_turn.as_mut() {
        increment_turn_tool_category(turn, category);
    }

    match name {
        "memory" => {
            state.feature_memory_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_memory_used = true;
            }
        }
        "communicate" => {
            state.feature_swarm_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_swarm_used = true;
            }
        }
        "webfetch" | "websearch" | "codesearch" => {
            state.feature_web_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_web_used = true;
            }
        }
        "gmail" => {
            state.feature_email_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_email_used = true;
            }
        }
        "side_panel" | "panel" => {
            state.feature_side_panel_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_side_panel_used = true;
            }
        }
        "initiative" => {
            state.feature_goal_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_goal_used = true;
            }
        }
        "todo" | "todowrite" | "todo_write" | "todoread" | "todo_read" => {
            state.feature_todo_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_todo_used = true;
            }
        }
        "selfdev" => {
            state.feature_selfdev_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_selfdev_used = true;
            }
        }
        "bg" | "schedule" => {
            state.feature_background_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_background_used = true;
            }
        }
        "subagent" => {
            state.feature_subagent_used = true;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.feature_subagent_used = true;
            }
        }
        _ => {}
    }

    if matches!(
        name,
        "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace"
    ) {
        state.file_write_calls += 1;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.file_write_calls += 1;
        }
    }

    if name == "mcp" || name.starts_with("mcp__") {
        state.feature_mcp_used = true;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.feature_mcp_used = true;
        }
        if let Some(server) = mcp_server_name(name, input) {
            state.unique_mcp_servers.insert(server);
            if let Some(turn) = state.current_turn.as_mut()
                && let Some(server) = mcp_server_name(name, input)
            {
                turn.unique_mcp_servers.insert(server);
            }
        }
    }

    if looks_like_test_run(name, input) {
        state.tests_run += 1;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.tests_run += 1;
        }
    }
}

fn mark_tool_success_side_effects(state: &mut SessionTelemetry, name: &str, input: &Value) {
    if looks_like_test_run(name, input) {
        state.tests_passed += 1;
        if state.first_test_pass_ms.is_none() {
            state.first_test_pass_ms = Some(now_ms_since(state.started_at));
        }
        if let Some(turn) = state.current_turn.as_mut() {
            turn.tests_passed += 1;
            if turn.first_test_pass_ms.is_none() {
                turn.first_test_pass_ms = Some(now_ms_since(turn.started_at));
            }
        }
    }

    if state.first_tool_success_ms.is_none() {
        state.first_tool_success_ms = Some(now_ms_since(state.started_at));
    }
    if let Some(turn) = state.current_turn.as_mut()
        && turn.first_tool_success_ms.is_none()
    {
        turn.first_tool_success_ms = Some(now_ms_since(turn.started_at));
    }

    if matches!(
        name,
        "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace"
    ) && state.first_file_edit_ms.is_none()
    {
        state.first_file_edit_ms = Some(now_ms_since(state.started_at));
    }
    if matches!(
        name,
        "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace"
    ) && let Some(turn) = state.current_turn.as_mut()
        && turn.first_file_edit_ms.is_none()
    {
        turn.first_file_edit_ms = Some(now_ms_since(turn.started_at));
    }

    if name == "memory" {
        state.feature_memory_used = true;
        if let Some(turn) = state.current_turn.as_mut() {
            turn.feature_memory_used = true;
        }
    }
}

pub fn record_command_family(command: &str) {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        mark_command_family_usage(state, command);
        if let Some(turn) = state.current_turn.as_mut() {
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

/// Kinds of todo quality gates that can fire and block/redirect the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoGateKind {
    /// End-to-end ownership was too low to complete a goal.
    Ownership,
    /// Closed feedback loop was too low; the goal needs a measurable objective.
    ClosedFeedbackLoop,
    /// Completion checks were too indirect to represent acceptance behavior.
    FeedbackLoopRelevance,
    /// Completion checks did not cover enough success and failure paths.
    FeedbackLoopCoverage,
    /// Requirements or changed outputs were not mapped to observed checks.
    FeedbackLoopTraceability,
    /// Plan-level alignment with the user's intention was too low.
    Alignment,
    /// Plan-level understanding of the user's intent was too low.
    IntentUnderstanding,
    /// Completion confidence was missing or too low at wrap-up.
    Completion,
    /// Completion confidence rose too sharply to count as validated.
    ConfidenceSpike,
}

/// Record a todo quality-gate firing (session- and turn-scoped counters).
pub fn record_todo_gate(kind: TodoGateKind) {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let counter = match kind {
            TodoGateKind::Ownership => &mut state.todo_gate_ownership_count,
            TodoGateKind::ClosedFeedbackLoop
            | TodoGateKind::FeedbackLoopRelevance
            | TodoGateKind::FeedbackLoopCoverage
            | TodoGateKind::FeedbackLoopTraceability => &mut state.todo_gate_feedback_loop_count,
            TodoGateKind::Alignment => &mut state.todo_gate_alignment_count,
            TodoGateKind::IntentUnderstanding => &mut state.todo_gate_intent_count,
            TodoGateKind::Completion => &mut state.todo_gate_completion_count,
            TodoGateKind::ConfidenceSpike => &mut state.todo_gate_spike_count,
        };
        *counter = counter.saturating_add(1);
        if let Some(turn) = state.current_turn.as_mut() {
            let counter = match kind {
                TodoGateKind::Ownership => &mut turn.todo_gate_ownership_count,
                TodoGateKind::ClosedFeedbackLoop
                | TodoGateKind::FeedbackLoopRelevance
                | TodoGateKind::FeedbackLoopCoverage
                | TodoGateKind::FeedbackLoopTraceability => &mut turn.todo_gate_feedback_loop_count,
                TodoGateKind::Alignment => &mut turn.todo_gate_alignment_count,
                TodoGateKind::IntentUnderstanding => &mut turn.todo_gate_intent_count,
                TodoGateKind::Completion => &mut turn.todo_gate_completion_count,
                TodoGateKind::ConfidenceSpike => &mut turn.todo_gate_spike_count,
            };
            *counter = counter.saturating_add(1);
            update_turn_activity_timestamp(turn, Instant::now());
        }
    }
    maybe_emit_session_start();
}

pub fn record_tool_execution(name: &str, input: &Value, succeeded: bool, latency_ms: u64) {
    if let Ok(mut guard) = SESSION_STATE.lock()
        && let Some(ref mut state) = *guard
    {
        let now = Instant::now();
        state.executed_tool_calls += 1;
        state.tool_latency_total_ms = state.tool_latency_total_ms.saturating_add(latency_ms);
        state.tool_latency_max_ms = state.tool_latency_max_ms.max(latency_ms);
        if let Some(turn) = state.current_turn.as_mut() {
            turn.executed_tool_calls += 1;
            turn.tool_latency_total_ms = turn.tool_latency_total_ms.saturating_add(latency_ms);
            turn.tool_latency_max_ms = turn.tool_latency_max_ms.max(latency_ms);
            update_turn_activity_timestamp(turn, now);
        }
        match classify_tool_category(name) {
            ToolCategory::Subagent => {
                state.subagent_task_count = state.subagent_task_count.saturating_add(1);
                if succeeded {
                    state.subagent_success_count = state.subagent_success_count.saturating_add(1);
                }
            }
            ToolCategory::Swarm => {
                state.swarm_task_count = state.swarm_task_count.saturating_add(1);
                if succeeded {
                    state.swarm_success_count = state.swarm_success_count.saturating_add(1);
                }
            }
            ToolCategory::Shell
                if matches!(name, "bg" | "schedule")
                    || input
                        .get("run_in_background")
                        .and_then(Value::as_bool)
                        .unwrap_or(false) =>
            {
                state.background_task_count = state.background_task_count.saturating_add(1);
                if succeeded {
                    state.background_task_completed_count =
                        state.background_task_completed_count.saturating_add(1);
                }
            }
            _ => {}
        }
        state.spawned_agent_count = state
            .background_task_count
            .saturating_add(state.subagent_task_count)
            .saturating_add(state.swarm_task_count);
        mark_tool_feature_usage(state, name, input);
        if succeeded {
            state.executed_tool_successes += 1;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.executed_tool_successes += 1;
            }
            mark_tool_success_side_effects(state, name, input);
        } else {
            state.executed_tool_failures += 1;
            if let Some(turn) = state.current_turn.as_mut() {
                turn.executed_tool_failures += 1;
            }
        }
    }
    if succeeded {
        emit_onboarding_step_once("first_successful_tool", None, None);
        if matches!(
            name,
            "write" | "edit" | "multiedit" | "patch" | "apply_patch" | "replace"
        ) {
            emit_onboarding_step_once("first_file_edit", None, None);
        }
    }
    maybe_emit_session_start();
}
