// Purpose: Propose, approve, reject, resync and inspect the swarm plan and assign or control its tasks.
// Invariants: Automatic assignment spawns a worker only when requested and the server reports no available agent, and reassign, replace and salvage require a target session.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/plans.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-base/src/protocol.rs
// └── external: anyhow [runtime]
use super::*;

async fn fetch_plan_status(session_id: &str) -> Result<PlanGraphStatus> {
    let request = Request::CommPlanStatus {
        id: REQUEST_ID,
        session_id: session_id.to_string(),
    };
    match send_request(request).await {
        Ok(ServerEvent::CommPlanStatusResponse { summary, .. }) => Ok(summary),
        Ok(response) => {
            ensure_success(&response)?;
            Err(anyhow::anyhow!("No plan status returned."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to get plan status: {}", e)),
    }
}

fn format_plan_followup(summary: &PlanGraphStatus) -> String {
    format_comm_plan_followup(summary)
}

pub(super) async fn propose_plan(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let items = params
        .plan_items
        .ok_or_else(|| anyhow::anyhow!("'plan_items' is required for propose_plan action"))?;
    if items.is_empty() {
        return Err(anyhow::anyhow!(
            "'plan_items' must include at least one item"
        ));
    }
    let item_count = items.len() as u64;

    let request = Request::CommProposePlan {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        items,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Plan proposal submitted ({} items).",
                item_count
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to propose plan: {}", e)),
    }
}

pub(super) async fn approve_plan(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let proposer = params
        .proposer_session
        .ok_or_else(|| anyhow::anyhow!("'proposer_session' is required for approve_plan action"))?;

    let request = Request::CommApprovePlan {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        proposer_session: proposer.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Approved plan proposal from {}",
                proposer
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to approve plan: {}", e)),
    }
}

pub(super) async fn reject_plan(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let proposer = params
        .proposer_session
        .ok_or_else(|| anyhow::anyhow!("'proposer_session' is required for reject_plan action"))?;
    let reason = params.reason.clone();

    let request = Request::CommRejectPlan {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        proposer_session: proposer.clone(),
        reason: reason.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            let reason_msg = reason
                .as_ref()
                .map(|r| format!(" (reason: {})", r))
                .unwrap_or_default();
            Ok(ToolOutput::new(format!(
                "Rejected plan proposal from {}{}",
                proposer, reason_msg
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to reject plan: {}", e)),
    }
}

pub(super) async fn plan_status(ctx: ToolContext) -> Result<ToolOutput> {
    let summary = fetch_plan_status(&ctx.session_id).await?;
    Ok(format_plan_status(&summary))
}

pub(super) async fn resync_plan(ctx: ToolContext) -> Result<ToolOutput> {
    let request = Request::CommResyncPlan {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("Swarm plan re-synced to your session."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to resync plan: {}", e)),
    }
}

pub(super) async fn assign_task(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = params
        .target_session
        .clone()
        .unwrap_or_else(|| "next available agent".to_string());
    let spawn_if_needed = params.spawn_if_needed.unwrap_or(false);
    let prefer_spawn = params.prefer_spawn.unwrap_or(false);

    if prefer_spawn && params.target_session.is_none() {
        let spawned_session = spawn_assignment_session(&ctx, &params).await?;
        return assign_task_to_session(
            &ctx,
            &params,
            spawned_session,
            " (spawned by planner preference)",
        )
        .await;
    }

    let request = Request::CommAssignTask {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: params.target_session.clone(),
        task_id: params.task_id.clone(),
        message: params.message.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommAssignTaskResponse {
            task_id,
            target_session,
            ..
        }) => {
            let mut output = format!("Task '{}' assigned to {}", task_id, target_session);
            if let Ok(summary) = fetch_plan_status(&ctx.session_id).await {
                output.push_str(&format!("\n{}", format_plan_followup(&summary)));
            }
            Ok(ToolOutput::new(output))
        }
        Ok(response)
            if spawn_if_needed
                && params.target_session.is_none()
                && auto_assignment_needs_spawn(&response) =>
        {
            let spawned_session = spawn_assignment_session(&ctx, &params).await?;
            assign_task_to_session(&ctx, &params, spawned_session, " (spawned automatically)").await
        }
        Ok(response) => {
            ensure_success(&response)?;
            let msg = params.task_id.as_deref().map_or_else(
                || format!("Assigned next runnable task to {}", target),
                |task_id| format!("Task '{}' assigned to {}", task_id, target),
            );
            Ok(ToolOutput::new(msg))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to assign task: {}", e)),
    }
}

pub(super) async fn assign_next(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = params
        .target_session
        .clone()
        .unwrap_or_else(|| "next available agent".to_string());

    let request = Request::CommAssignNext {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: params.target_session.clone(),
        working_dir: params.working_dir.clone(),
        prefer_spawn: params.prefer_spawn,
        spawn_if_needed: params.spawn_if_needed,
        message: params.message.clone(),
        model: params.model.clone(),
        // Worker effort is not agent-controlled: the server applies
        // `agents.swarm_effort` (default "low").
        effort: None,
    };

    match send_request(request).await {
        Ok(ServerEvent::CommAssignTaskResponse {
            task_id,
            target_session,
            ..
        }) => Ok(ToolOutput::new(format!(
            "Task '{}' assigned to {}",
            task_id, target_session
        ))),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Assigned next runnable task to {}",
                target
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to assign next task: {}", e)),
    }
}

pub(super) async fn control_task(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let task_id = match params.task_id.clone() {
        Some(task_id) => task_id,
        None if params.target_session.is_some() => String::new(),
        None => {
            return Err(anyhow::anyhow!(
                "'task_id' is required for {} action unless 'target_session' uniquely identifies the assigned task. Use `swarm list`/`swarm plan_status` to inspect assignments, or pass task_id explicitly.",
                params.action
            ));
        }
    };
    if matches!(params.action.as_str(), "reassign" | "replace" | "salvage")
        && params.target_session.is_none()
    {
        return Err(anyhow::anyhow!(
            "'target_session' is required for {} action",
            params.action
        ));
    }

    let control_action = if params.action == "start_task" {
        "start".to_string()
    } else {
        params.action.clone()
    };

    let request = Request::CommTaskControl {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        action: control_action.clone(),
        task_id: task_id.clone(),
        target_session: params.target_session.clone(),
        message: params.message.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommTaskControlResponse {
            task_id,
            action,
            target_session,
            status,
            summary,
            ..
        }) => {
            let mut output = format!("Task '{}' {}", task_id, action);
            if let Some(target_session) = target_session {
                output.push_str(&format!(" -> {}", target_session));
            }
            output.push_str(&format!("\nStatus: {}", status));
            if !summary.next_ready_ids.is_empty() {
                output.push_str(&format!(
                    "\nNext ready: {}",
                    summary.next_ready_ids.join(", ")
                ));
            }
            if !summary.newly_ready_ids.is_empty() {
                output.push_str(&format!(
                    "\nNewly ready: {}",
                    summary.newly_ready_ids.join(", ")
                ));
            }
            Ok(ToolOutput::new(output))
        }
        Ok(response) => {
            ensure_success(&response)?;
            let target_suffix = params
                .target_session
                .as_deref()
                .map(|target| format!(" -> {}", target))
                .unwrap_or_default();
            Ok(ToolOutput::new(format!(
                "Task '{}' {}{}",
                task_id, params.action, target_suffix
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to {} task: {}", control_action, e)),
    }
}
