// Purpose: Compose swarm action modules and capture the working directory prompt for each tool instance.
// Invariants: Keep the prompt stable after construction and advertise only the selected canonical actions.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/directory.rs
// ├── crates/jcode-app-core/src/tool/communicate/dispatch.rs
// ├── crates/jcode-app-core/src/tool/communicate/input.rs
// ├── crates/jcode-app-core/src/tool/communicate/messaging.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/plans.rs
// ├── crates/jcode-app-core/src/tool/communicate/status.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-app-core/src/tool/communicate_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
// ├── crates/jcode-app-core/src/tool/swarm_model_schema.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/agent/prompting_profile_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent_tests/tool_streaming/interleave.rs
// ├── crates/jcode-app-core/src/tool/communicate/directory.rs
// ├── crates/jcode-app-core/src/tool/communicate/dispatch.rs
// ├── crates/jcode-app-core/src/tool/communicate/input.rs
// ├── crates/jcode-app-core/src/tool/communicate/messaging.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/plans.rs
// ├── crates/jcode-app-core/src/tool/communicate/status.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-app-core/src/tool/communicate_schema_tests.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/actions.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/assign_next.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/assignment.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/background_wait.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/end_to_end.rs
// ├── crates/jcode-app-core/src/tool/communicate_tests/messaging.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// └── crates/jcode-app-core/src/tool/swarm_model_schema.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

use super::{Tool, ToolContext, ToolOutput};
use crate::plan::PlanItem;
use crate::protocol::{
    AgentInfo, AgentStatusSnapshot, AwaitedMemberStatus, CommDeliveryMode, ContextEntry,
    HistoryMessage, PlanGraphStatus, Request, ServerEvent, SwarmChannelInfo, ToolCallSummary,
    comm_cleanup_candidate_session_ids, default_comm_await_target_statuses,
    default_comm_cleanup_target_statuses, format_comm_awaited_members_with_reports,
    format_comm_channels, format_comm_context_entries, format_comm_context_history,
    format_comm_members, format_comm_plan_followup, format_comm_plan_status,
    format_comm_status_snapshot, format_comm_tool_summary, latest_assistant_comm_report,
    resolve_optional_comm_target_session,
};
use anyhow::Result;
use async_trait::async_trait;
use jcode_swarm_core::{derive_swarm_task_label, validate_swarm_tldr};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

mod transport;
use transport::{REQUEST_ID, check_error, ensure_success, send_request, send_request_with_timeout};
#[path = "communicate_helpers_01.rs"]
mod aliases;
use aliases::canonical_swarm_action;
mod input;
use input::CommunicateInput;
mod output;
pub(super) use output::format_swarm_directory;
use output::*;
mod workers;
use workers::*;
mod directory;
mod messaging;
mod plans;
mod status;

pub struct CommunicateTool {
    /// Full tool description including the user-tunable swarm prompt
    /// (model-routing guidance loaded from `swarm-prompt.md`). Computed once at
    /// registry construction so `description()` can hand out a borrowed str.
    description: String,
}

impl CommunicateTool {
    pub fn new() -> Self {
        Self::new_for_working_dir(None)
    }

    fn new_for_working_dir(working_dir: Option<&std::path::Path>) -> Self {
        Self {
            description: Self::description_with_prompt(&crate::prompt::load_swarm_prompt(
                working_dir,
            )),
        }
    }

    pub(crate) fn description_with_prompt(swarm_prompt: &str) -> String {
        const BASE_DESCRIPTION: &str =
            "Coordinate agents: spawn workers with a prompt, message them, and manage swarm plans.";
        if swarm_prompt.is_empty() {
            BASE_DESCRIPTION.to_string()
        } else {
            format!(
                "{BASE_DESCRIPTION}\n\nSwarm prompt (user-tunable via ~/.jcode/swarm-prompt.md):\n{swarm_prompt}"
            )
        }
    }
}

/// Swarm actions advertised to models. Real usage is dominated by messaging,
/// listing and spawning; the plan/task-graph actions (propose_plan,
/// assign_task, assign_next, resync_plan, ...) are subsumed by worker-owned
/// todo lanes, which the server dispatches itself, and lane-owning `spawn`. Unlisted actions still
/// execute for old transcripts and scripts, they are just not offered.
const ADVERTISED_SWARM_ACTIONS: &[&str] = &[
    "spawn",
    "message",
    "status",
    "plan_status",
    "list",
    "summary",
    "await_members",
    "stop",
    "resume",
    "retry",
    "list_models",
    "list_swarms",
];

#[path = "swarm_model_schema.rs"]
mod swarm_model_schema;
use swarm_model_schema::apply_swarm_model_policy;

mod dispatch;

#[cfg(test)]
#[path = "communicate_tests.rs"]
mod tests;
