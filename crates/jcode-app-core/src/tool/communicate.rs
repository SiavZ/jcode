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
#[async_trait]
impl Tool for CommunicateTool {
    fn name(&self) -> &str {
        "swarm"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters_schema(&self) -> Value {
        let mut schema = json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "intent": super::intent_schema_property(),
                "action": {
                    "type": "string",
                    "enum": ADVERTISED_SWARM_ACTIONS
                },
                "message": {
                    "type": "string",
                    "description": "Routes to to_session, then channel, else broadcasts (coordinator only)."
                },
                "tldr": {
                    "type": "string",
                    "description": "Summary under ~120 chars; auto-derived if omitted."
                },
                "to_session": {
                    "type": "string",
                    "description": "Agent ID/unique name."
                },
                "to_swarm": {
                    "type": "string",
                    "description": "Swarm ID/label; targets to_session or its coordinator."
                },
                "channel": {
                    "type": "string",
                    "description": "Prefer DMs."
                },
                "label": {
                    "type": "string",
                    "minLength": 1,
                    "description": "Required for spawn: todo lane (source of truth)."
                },
                "phase": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Spawn lane phase; defaults to active phase."
                },
                "working_dir": {
                    "type": "string"
                },
                "prompt": {
                    "type": "string",
                    "description": "Extra spawn context, not lane tasks."
                },
                "tasks": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Spawn: ordered todos seeded into the lane. Give each worker a multi-item lane, not one tiny task."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "Max summary items."
                },
                "task_id": {
                    "type": "string",
                    "description": "Plan task; auto-selected if omitted."
                },
                "spawn_mode": {
                    "type": "string",
                    "enum": ["visible", "headless", "inline", "auto"],
                    "description": "Omit to use the user's configured mode. Set only when the user asks for one."
                },
                "session_ids": {
                    "type": "array",
                    "items": {"type": "string"}
                },
                "mode": {
                    "type": "string",
                    "enum": ["all", "any"],
                    "description": "await_members."
                },
                "target_status": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "await_members; defaults to ready/completed/stopped/failed."
                },
                "timeout_minutes": {
                    "type": "integer",
                    "minimum": 1,
                    "description": "await_members; returned ID can be used in todo.waiting_on."
                },
                "notify": {
                    "type": "boolean",
                    "description": "await_members: default true."
                },
                "force": {
                    "type": "boolean",
                    "description": "stop: allow stopping non-owned/user-created sessions; default false."
                },
                "wake": {
                    "type": "boolean",
                    "description": "Wake on message/await completion; default true."
                },
                "delivery": {
                    "type": "string",
                    "enum": ["notify", "interrupt", "wake"]
                },
            }
        });

        // Advertise one spelling per capability. target_session and
        // initial_message remain accepted by execute for older callers.
        // required_spawn_label checks spawn's conditional requirement locally,
        // before dispatch, without repeating the action enum in schema branches.

        apply_swarm_model_policy(&mut schema, &crate::config::config().agents);
        schema
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let mut params: CommunicateInput = serde_json::from_value(input)?;
        crate::config::config()
            .agents
            .validate_swarm_model_request(params.model.as_deref())
            .map_err(anyhow::Error::msg)?;

        // `to_session` and `target_session` both name a single session id. Historically
        // different actions required different field names (e.g. `dm` wanted `to_session`
        // while `assign_role`/`summary`/`status`/`start`/`resume` wanted `target_session`),
        // which models frequently confuse, producing repeated "'to_session' is required" /
        // "'target_session' is required" errors. Treat the two fields as interchangeable
        // aliases so either name works for any action that targets a session.
        match (params.to_session.is_some(), params.target_session.is_some()) {
            (true, false) => params.target_session = params.to_session.clone(),
            (false, true) => params.to_session = params.target_session.clone(),
            _ => {}
        }

        // Normalize common action synonyms that models invent (e.g. `inbox`, `send`,
        // `msg`) so a near-miss verb maps to the real action instead of erroring out.
        params.action = canonical_swarm_action(&params.action).to_string();

        match params.action.as_str() {
            "share" | "share_append" => messaging::share(ctx, params).await,
            "read" => messaging::read(ctx, params).await,
            "message" => messaging::message(ctx, params).await,
            "broadcast" => messaging::broadcast(ctx, params).await,
            "dm" => messaging::dm(ctx, params).await,
            "channel" => messaging::channel(ctx, params).await,
            "list" => directory::list(ctx).await,
            "list_swarms" => directory::list_swarms(ctx).await,
            "set_swarm_label" => directory::set_swarm_label(ctx, params).await,
            "list_channels" => directory::list_channels(ctx).await,
            "channel_members" => directory::channel_members(ctx, params).await,
            "propose_plan" => plans::propose_plan(ctx, params).await,
            "approve_plan" => plans::approve_plan(ctx, params).await,
            "reject_plan" => plans::reject_plan(ctx, params).await,
            "spawn" => workers::spawn(ctx, params).await,
            "list_models" => directory::list_models(ctx).await,
            "stop" => workers::stop(ctx, params).await,
            "cleanup" => cleanup_swarm_workers(&ctx, &params)
                .await
                .map(ToolOutput::new),

            "assign_role" => workers::assign_role(ctx, params).await,
            "status" => status::status(ctx, params).await,
            // Compatibility for old transcripts and scripts only. Worker output is
            // collected automatically, so this action is not advertised to models.
            "report" => status::report(ctx, params).await,
            "plan_status" => plans::plan_status(ctx).await,
            "summary" => status::summary(ctx, params).await,
            "read_context" => status::read_context(ctx, params).await,
            "resync_plan" => plans::resync_plan(ctx).await,
            "assign_task" => plans::assign_task(ctx, params).await,
            "assign_next" => plans::assign_next(ctx, params).await,
            "launch" | "run_plan" | "fill_slots" => Err(anyhow::anyhow!(
                "'{}' was removed. Mark a todo lane `owner: \"worker\"` (todo phases[].lanes[].owner, \
                 or update lane_owner) and the server spawns a worker for it as soon as its \
                 dependencies are met. Use `plan_status` to watch lanes.",
                params.action
            )),

            "start" | "start_task" | "wake" | "resume" | "retry" | "reassign" | "replace"
            | "salvage" => plans::control_task(ctx, params).await,
            "subscribe_channel" => directory::subscribe_channel(ctx, params).await,
            "unsubscribe_channel" => directory::unsubscribe_channel(ctx, params).await,
            "await_members" => status::await_members(ctx, params).await,
            _ => Err(anyhow::anyhow!(
                "Unknown action '{}'. Valid actions: share, share_append, read, message, broadcast, dm, channel, list, list_channels, channel_members, \
                 propose_plan, approve_plan, reject_plan, spawn, stop, assign_role, status, plan_status, summary, read_context, \
                 resync_plan, assign_task, assign_next, cleanup, start, start_task, wake, resume, retry, reassign, replace, salvage, subscribe_channel, unsubscribe_channel, await_members. \
                 To read messages addressed to you, use action='read'.",
                params.action
            )),
        }
    }
}

#[cfg(test)]
#[path = "communicate_tests.rs"]
mod tests;
