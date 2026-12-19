// Purpose: Wrap shared swarm formatters as tool outputs and render the live swarm directory and swarm model catalog.
// Invariants: Formatting reads only supplied server data and marks the caller's own swarm and unavailable model routes without issuing requests.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
use super::*;

pub(super) fn format_context_entries(entries: &[ContextEntry]) -> ToolOutput {
    ToolOutput::new(format_comm_context_entries(entries))
}

pub(super) fn format_members(ctx: &ToolContext, members: &[AgentInfo]) -> ToolOutput {
    ToolOutput::new(format_comm_members(&ctx.session_id, members))
}

pub(super) fn format_tool_summary(target: &str, calls: &[ToolCallSummary]) -> ToolOutput {
    ToolOutput::new(format_comm_tool_summary(target, calls))
}

pub(super) fn format_status_snapshot(snapshot: &AgentStatusSnapshot) -> ToolOutput {
    ToolOutput::new(format_comm_status_snapshot(snapshot))
}

pub(super) fn format_plan_status(summary: &PlanGraphStatus) -> ToolOutput {
    ToolOutput::new(format_comm_plan_status(summary))
}

pub(super) fn format_context_history(target: &str, messages: &[HistoryMessage]) -> ToolOutput {
    ToolOutput::new(format_comm_context_history(target, messages))
}

#[cfg(test)]
pub(super) fn format_awaited_members(
    completed: bool,
    summary: &str,
    members: &[AwaitedMemberStatus],
) -> ToolOutput {
    format_awaited_members_with_reports(completed, summary, members, &HashMap::new())
}

pub(super) fn latest_assistant_report(messages: &[HistoryMessage]) -> Option<String> {
    latest_assistant_comm_report(messages)
}

pub(super) fn resolve_optional_target_session(
    target: Option<String>,
    current_session: &str,
) -> String {
    resolve_optional_comm_target_session(target, current_session)
}

pub(super) fn format_awaited_members_with_reports(
    completed: bool,
    summary: &str,
    members: &[AwaitedMemberStatus],
    reports: &HashMap<String, String>,
) -> ToolOutput {
    ToolOutput::new(format_comm_awaited_members_with_reports(
        completed, summary, members, reports,
    ))
}

pub(super) fn default_await_target_statuses() -> Vec<String> {
    default_comm_await_target_statuses()
}

/// Render the `list_swarms` directory: one line per live swarm with label,
/// id, coordinator, and member count. The caller's own swarm is marked.
pub(in crate::tool) fn format_swarm_directory(swarms: &[crate::protocol::SwarmInfo]) -> String {
    if swarms.is_empty() {
        return "No live swarms.".to_string();
    }
    let mut out = String::from("Live swarms:\n\n");
    for swarm in swarms {
        let name = swarm.label.as_deref().unwrap_or("(unlabeled)");
        let own = if swarm.is_own { " [yours]" } else { "" };
        let coordinator = match (&swarm.coordinator_name, &swarm.coordinator_session_id) {
            (Some(name), Some(id)) => format!("{name} [{id}]"),
            (None, Some(id)) => id.clone(),
            _ => "none".to_string(),
        };
        out.push_str(&format!(
            "- {name}{own}\n  id: {}\n  coordinator: {coordinator}\n  members: {}\n",
            swarm.swarm_id, swarm.member_count
        ));
    }
    out.push_str(
        "\nCross-swarm DM: action=dm with to_swarm=<label or id> and optional to_session (defaults to that swarm's coordinator).",
    );
    out
}

pub(super) fn format_channels(channels: &[SwarmChannelInfo]) -> ToolOutput {
    ToolOutput::new(format_comm_channels(channels))
}

/// Render the swarm model catalog for the `list_models` action: the current
/// (spawn-default) model, any config pin, and one line per route with
/// availability, auth method, and a relative cost estimate.
pub(super) fn format_swarm_model_list(
    current_model: Option<&str>,
    configured_swarm_model: Option<&str>,
    model_routes: &[jcode_provider_core::ModelRoute],
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Current coordinator model: {}\n",
        current_model.unwrap_or("unknown")
    ));
    match configured_swarm_model {
        Some(pin) if !pin.trim().is_empty() => {
            out.push_str(&format!("Configured agents.swarm_model default: {pin}\n"));
        }
        _ => out.push_str(
            "No agents.swarm_model default configured (workers inherit the coordinator's model).\n",
        ),
    }
    if model_routes.is_empty() {
        out.push_str("\nNo model routes reported. Omit model to use the configured default.");
        return out;
    }
    out.push_str("\nModel routes (informational only, overrides require agents.swarm_model_selection and an exact agents.swarm_model_allowlist entry):\n");
    for route in model_routes {
        let availability = if route.available {
            ""
        } else {
            " [unavailable]"
        };
        let cost = route
            .estimated_reference_cost_micros()
            .map(|micros| format!(" ~${:.2}/ref-task", micros as f64 / 1_000_000.0))
            .unwrap_or_default();
        let detail = if route.detail.is_empty() {
            String::new()
        } else {
            format!(" ({})", route.detail)
        };
        out.push_str(&format!(
            "- {} via {} [{}]{}{}{}\n",
            route.model, route.provider, route.api_method, availability, cost, detail
        ));
    }
    out
}
