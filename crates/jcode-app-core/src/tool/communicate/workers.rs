// Purpose: Spawn, stop, clean up and assign roles to swarm workers and seed each spawned worker's todo lane.
// Invariants: An explicit spawn persists its lane in the coordinator's todos before the spawn request and cleanup stops only candidates selected by the shared cleanup policy.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/workers.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/input.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

pub(super) fn fresh_spawn_request_nonce(ctx: &ToolContext) -> String {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{}-{}-{}", ctx.session_id, ctx.message_id, now_ms)
}

pub(super) fn default_cleanup_target_statuses() -> Vec<String> {
    default_comm_cleanup_target_statuses()
}

pub(super) fn cleanup_candidate_session_ids(
    owner_session_id: &str,
    members: &[AgentInfo],
    target_status: &[String],
    requested_session_ids: &[String],
    force: bool,
) -> Vec<String> {
    comm_cleanup_candidate_session_ids(
        owner_session_id,
        members,
        target_status,
        requested_session_ids,
        force,
    )
}

pub(super) fn auto_assignment_needs_spawn(response: &ServerEvent) -> bool {
    check_error(response).is_some_and(|message| {
        message.contains(
            "No ready or completed swarm agents are available for automatic task assignment",
        )
    })
}

async fn fetch_swarm_members(session_id: &str) -> Result<Vec<AgentInfo>> {
    let request = Request::CommList {
        id: REQUEST_ID,
        session_id: session_id.to_string(),
    };
    match send_request(request).await {
        Ok(ServerEvent::CommMembers { members, .. }) => Ok(members),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(Vec::new())
        }
        Err(e) => Err(anyhow::anyhow!("Failed to list swarm members: {}", e)),
    }
}

pub(super) async fn cleanup_swarm_workers(
    ctx: &ToolContext,
    params: &CommunicateInput,
) -> Result<String> {
    let members = fetch_swarm_members(&ctx.session_id).await?;
    let target_status = params
        .target_status
        .clone()
        .unwrap_or_else(default_cleanup_target_statuses);
    let session_ids = params.session_ids.clone().unwrap_or_default();
    let force = params.force.unwrap_or(false);
    let candidates = cleanup_candidate_session_ids(
        &ctx.session_id,
        &members,
        &target_status,
        &session_ids,
        force,
    );

    if candidates.is_empty() {
        return Ok(format!(
            "No cleanup candidates found. Default cleanup only stops sessions spawned by this coordinator with status in [{}].",
            target_status.join(", ")
        ));
    }

    Ok(stop_swarm_sessions(ctx, candidates, force).await.describe())
}

/// Result of stopping a batch of swarm sessions: which stops succeeded and
/// which failed (with reasons). Split from the human-readable formatting so
/// callers like the mid-run capacity recovery can count freed slots.
struct WorkerCleanupOutcome {
    stopped: Vec<String>,
    failed: Vec<String>,
}

impl WorkerCleanupOutcome {
    fn describe(&self) -> String {
        let mut output = String::new();
        if self.stopped.is_empty() {
            output.push_str("Stopped no swarm workers.");
        } else {
            output.push_str(&format!(
                "Stopped {} swarm worker(s): {}",
                self.stopped.len(),
                self.stopped.join(", ")
            ));
        }
        if !self.failed.is_empty() {
            output.push_str(&format!(
                "\nFailed to stop {} worker(s): {}",
                self.failed.len(),
                self.failed.join(", ")
            ));
        }
        output
    }
}

async fn stop_swarm_sessions(
    ctx: &ToolContext,
    candidates: Vec<String>,
    force: bool,
) -> WorkerCleanupOutcome {
    let mut stopped = Vec::new();
    let mut failed = Vec::new();
    for target in candidates {
        let request = Request::CommStop {
            id: REQUEST_ID,
            session_id: ctx.session_id.clone(),
            target_session: target.clone(),
            force: Some(force),
        };
        match send_request(request).await {
            Ok(response) => match ensure_success(&response) {
                Ok(()) => stopped.push(target),
                Err(error) => failed.push(format!("{} ({})", target, error)),
            },
            Err(error) => failed.push(format!("{} ({})", target, error)),
        }
    }
    WorkerCleanupOutcome { stopped, failed }
}

pub(super) async fn spawn_assignment_session(
    ctx: &ToolContext,
    params: &CommunicateInput,
) -> Result<String> {
    let spawn_request = Request::CommSpawn {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        working_dir: params.working_dir.clone(),
        initial_message: None,
        request_nonce: Some(fresh_spawn_request_nonce(ctx)),
        spawn_mode: params.spawn_mode.clone(),
        model: params.model.clone(),
        // Worker effort is not agent-controlled: the server applies
        // `agents.swarm_effort` (default "low").
        effort: None,
        label: None,
        agent: None,
        lane_id: None,
    };

    match send_request(spawn_request).await {
        Ok(ServerEvent::CommSpawnResponse { new_session_id, .. }) if !new_session_id.is_empty() => {
            Ok(new_session_id)
        }
        Ok(spawn_response) => {
            ensure_success(&spawn_response)?;
            Err(anyhow::anyhow!(
                "Spawn succeeded but new session ID was not returned."
            ))
        }
        Err(e) => Err(anyhow::anyhow!(
            "Failed to spawn agent for task assignment: {}",
            e
        )),
    }
}

pub(super) async fn assign_task_to_session(
    ctx: &ToolContext,
    params: &CommunicateInput,
    target_session: String,
    spawned_suffix: &str,
) -> Result<ToolOutput> {
    let retry_request = Request::CommAssignTask {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: Some(target_session.clone()),
        task_id: params.task_id.clone(),
        message: params.message.clone(),
    };

    match send_request(retry_request).await {
        Ok(ServerEvent::CommAssignTaskResponse { task_id, .. }) => Ok(ToolOutput::new(format!(
            "Task '{}' assigned to {}{}",
            task_id, target_session, spawned_suffix
        ))),
        Ok(retry_response) => {
            ensure_success(&retry_response)?;
            Ok(ToolOutput::new(format!(
                "Assigned next runnable task to {}{}",
                target_session, spawned_suffix
            )))
        }
        Err(e) => Err(anyhow::anyhow!(
            "Failed to assign task after selecting {}: {}",
            target_session,
            e
        )),
    }
}

pub(super) fn prepare_spawn_lane(
    session_id: &str,
    label: &str,
    phase: Option<u32>,
    prompt: Option<&str>,
    tasks: &[String],
) -> Result<(String, usize)> {
    let write = crate::todo::TodoWrite::lock(session_id)?;
    let todos = write.load()?;
    let title = derive_swarm_task_label(label).unwrap_or_else(|| label.to_owned());
    let mut n = todos.len() + 1;
    while todos.iter().any(|t| t.id == format!("lane-{n}")) {
        n += 1;
    }
    let (updated, lane_id) = crate::todo::stages::ensure_spawn_lane_with_tasks(
        &todos,
        label,
        phase,
        &title,
        prompt,
        &format!("lane-{n}"),
        tasks,
    );
    if updated != todos {
        write.save_lane(&updated, &lane_id)?;
    }
    let count = crate::todo::stages::lane_todos_for_worker(&updated, &lane_id).len();
    Ok((lane_id, count))
}

pub(super) async fn spawn(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let label = params.required_spawn_label()?;
    // Every spawned worker owns one lane in the coordinator's todo
    // list: the lane named `label` in `phase` (default: the active
    // phase). When it does not exist it is created with one todo
    // named after the label, with the prompt as its details. The
    // worker's own todo list is that lane and syncs only it.
    let prompt = params.spawn_initial_message();
    let (lane_id, seeded_count) = prepare_spawn_lane(
        &ctx.session_id,
        &label,
        params.phase,
        prompt.as_deref(),
        params.tasks.as_deref().unwrap_or_default(),
    )?;
    let request = Request::CommSpawn {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        working_dir: params.working_dir.clone(),
        initial_message: prompt,
        request_nonce: None,
        spawn_mode: params.spawn_mode.clone(),
        model: params.model.clone(),
        // Worker effort is not agent-controlled: the server applies
        // `agents.swarm_effort` (default "low").
        effort: None,
        label: Some(label),
        agent: params.agent.clone(),
        lane_id: Some(lane_id.clone()),
    };

    match send_request(request).await {
    Ok(ServerEvent::CommSpawnResponse { new_session_id, .. })
        if !new_session_id.is_empty() =>
    {
        Ok(ToolOutput::new(format!(
            "Spawned new agent: {new_session_id}\nLane {lane_id}: {seeded_count} todo item(s) prepopulated before startup and synced to your lane. The worker received its lane tasks automatically."
        ))
        .with_metadata(
            serde_json::json!({"session_id": new_session_id, "lane": lane_id, "seeded_todo_count": seeded_count, "lane_synced": true}),
        ))
    }
    Ok(response) => {
        ensure_success(&response)?;
        Err(anyhow::anyhow!(
            "Spawn succeeded but new session ID was not returned."
        ))
    }
    Err(e) => Err(anyhow::anyhow!("Failed to spawn agent: {}", e)),
}
}

pub(super) async fn stop(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = params
        .target_session
        .ok_or_else(|| anyhow::anyhow!("'target_session' is required for stop action"))?;

    let request = Request::CommStop {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: target.clone(),
        force: params.force,
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!("Stopped agent: {}", target)))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to stop agent: {}", e)),
    }
}

pub(super) async fn assign_role(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target_raw = params
        .target_session
        .ok_or_else(|| anyhow::anyhow!("'target_session' is required for assign_role action"))?;
    let role = params
        .role
        .ok_or_else(|| anyhow::anyhow!("'role' is required for assign_role action"))?;

    // Resolve "current" to the caller's own session ID
    let target = if target_raw == "current" {
        ctx.session_id.clone()
    } else {
        target_raw
    };

    let request = Request::CommAssignRole {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: target.clone(),
        role: role.clone(),
    };

    match send_request(request).await {
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new(format!(
                "Assigned role '{}' to {}",
                role, target
            )))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to assign role: {}", e)),
    }
}
