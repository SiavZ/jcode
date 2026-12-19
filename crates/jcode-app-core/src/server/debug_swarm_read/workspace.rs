// Purpose: Answer swarm plan, plan version, context, touches, conflicts and proposals debug queries as JSON.
// Invariants: Return None for commands it does not own and report plan readiness from the plan graph summary.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-base/src/plan.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
use super::*;
use crate::plan::{next_runnable_item_ids, summarize_plan_graph};

pub(super) async fn inspect(
    cmd: &str,
    swarm_state: &SwarmState,
    shared_context: &Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    file_touch: &FileTouchService,
) -> Result<Option<String>> {
    if cmd.starts_with("swarm:plan_version:") {
        let swarm_id = cmd.strip_prefix("swarm:plan_version:").unwrap_or("").trim();
        let runtime = swarm_state.load_runtime(swarm_id).await;
        let output = if let Some(vp) = runtime.plan.as_ref() {
            let summary = summarize_plan_graph(&vp.items);
            let next_ready_ids = next_runnable_item_ids(&vp.items, Some(8));
            serde_json::json!({
                "swarm_id": runtime.swarm_id,
                "version": vp.version,
                "item_count": vp.items.len(),
                "member_count": runtime.members.len(),
                "coordinator": runtime.coordinator_session_id,
                "stale_item_count": vp.items.iter().filter(|item| item.status == "running_stale").count(),
                "ready_item_count": summary.ready_ids.len(),
                "blocked_item_count": summary.blocked_ids.len(),
                "active_item_count": summary.active_ids.len(),
                "completed_item_count": summary.completed_ids.len(),
                "next_ready_ids": next_ready_ids,
                "cycle_ids": summary.cycle_ids,
                "unresolved_dependency_ids": summary.unresolved_dependency_ids,
            })
            .to_string()
        } else {
            serde_json::json!({
                "swarm_id": swarm_id,
                "version": 0,
                "item_count": 0,
                "stale_item_count": 0,
                "ready_item_count": 0,
                "blocked_item_count": 0,
                "active_item_count": 0,
                "completed_item_count": 0,
                "next_ready_ids": Vec::<String>::new(),
                "cycle_ids": Vec::<String>::new(),
                "unresolved_dependency_ids": Vec::<String>::new(),
            })
            .to_string()
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:plans" {
        let plans = swarm_state.plans.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for swarm_id in plans.keys() {
            let runtime = swarm_state.load_runtime(swarm_id).await;
            let Some(vp) = runtime.plan.as_ref() else {
                continue;
            };
            let summary = summarize_plan_graph(&vp.items);
            let next_ready_ids = next_runnable_item_ids(&vp.items, Some(8));
            out.push(serde_json::json!({
                "swarm_id": runtime.swarm_id,
                "item_count": vp.items.len(),
                "version": vp.version,
                "member_count": runtime.members.len(),
                "coordinator": runtime.coordinator_session_id,
                "plan_definition": vp.plan_definition(),
                "execution_state": vp.execution_state(),
                "participants": &vp.participants,
                "items": &vp.items,
                "task_progress": &vp.task_progress,
                "ready_ids": summary.ready_ids,
                "blocked_ids": summary.blocked_ids,
                "active_ids": summary.active_ids,
                "completed_ids": summary.completed_ids,
                "next_ready_ids": next_ready_ids,
                "cycle_ids": summary.cycle_ids,
                "unresolved_dependency_ids": summary.unresolved_dependency_ids,
            }));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:plan:") {
        let swarm_id = cmd.strip_prefix("swarm:plan:").unwrap_or("").trim();
        let runtime = swarm_state.load_runtime(swarm_id).await;
        let output = if let Some(vp) = runtime.plan.as_ref() {
            let summary = summarize_plan_graph(&vp.items);
            let next_ready_ids = next_runnable_item_ids(&vp.items, Some(8));
            serde_json::json!({
                "swarm_id": runtime.swarm_id,
                "version": vp.version,
                "member_count": runtime.members.len(),
                "coordinator": runtime.coordinator_session_id,
                "plan_definition": vp.plan_definition(),
                "execution_state": vp.execution_state(),
                "participants": &vp.participants,
                "items": &vp.items,
                "task_progress": &vp.task_progress,
                "ready_ids": summary.ready_ids,
                "blocked_ids": summary.blocked_ids,
                "active_ids": summary.active_ids,
                "completed_ids": summary.completed_ids,
                "next_ready_ids": next_ready_ids,
                "cycle_ids": summary.cycle_ids,
                "unresolved_dependency_ids": summary.unresolved_dependency_ids,
            })
            .to_string()
        } else {
            "[]".to_string()
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:context" {
        let ctx = shared_context.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (swarm_id, entries) in ctx.iter() {
            for (key, context) in entries.iter() {
                out.push(serde_json::json!({
                    "swarm_id": swarm_id,
                    "key": key,
                    "value": context.value,
                    "from_session": context.from_session,
                    "from_name": context.from_name,
                    "created_secs_ago": context.created_at.elapsed().as_secs(),
                    "updated_secs_ago": context.updated_at.elapsed().as_secs(),
                }));
            }
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:context:") {
        let arg = cmd.strip_prefix("swarm:context:").unwrap_or("").trim();
        let ctx = shared_context.read().await;
        let output = if let Some((swarm_id, key)) = arg.split_once(':') {
            if let Some(entries) = ctx.get(swarm_id) {
                if let Some(context) = entries.get(key) {
                    serde_json::json!({
                        "swarm_id": swarm_id,
                        "key": key,
                        "value": context.value,
                        "from_session": context.from_session,
                        "from_name": context.from_name,
                        "created_secs_ago": context.created_at.elapsed().as_secs(),
                        "updated_secs_ago": context.updated_at.elapsed().as_secs(),
                    })
                    .to_string()
                } else {
                    return Err(anyhow::anyhow!(
                        "No context key '{}' in swarm '{}'",
                        key,
                        swarm_id
                    ));
                }
            } else {
                return Err(anyhow::anyhow!("No context for swarm '{}'", swarm_id));
            }
        } else if let Some(entries) = ctx.get(arg) {
            let mut out: Vec<serde_json::Value> = Vec::new();
            for (key, context) in entries.iter() {
                out.push(serde_json::json!({
                    "key": key,
                    "value": context.value,
                    "from_session": context.from_session,
                    "from_name": context.from_name,
                    "created_secs_ago": context.created_at.elapsed().as_secs(),
                    "updated_secs_ago": context.updated_at.elapsed().as_secs(),
                }));
            }
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string())
        } else {
            "[]".to_string()
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:touches" {
        let touches = file_touch.snapshot().await;
        let members = swarm_state.members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (path, accesses) in touches.iter() {
            for access in accesses.iter() {
                let name = members
                    .get(&access.session_id)
                    .and_then(|m| m.friendly_name.clone());
                let timestamp_unix = access
                    .absolute_time
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                out.push(serde_json::json!({
                    "path": path.to_string_lossy(),
                    "session_id": access.session_id,
                    "session_name": name,
                    "op": access.op.as_str(),
                    "summary": access.summary,
                    "age_secs": access.timestamp.elapsed().as_secs(),
                    "timestamp_unix": timestamp_unix,
                }));
            }
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:touches:") {
        let arg = cmd.strip_prefix("swarm:touches:").unwrap_or("").trim();
        let touches = file_touch.snapshot().await;
        let members = swarm_state.members.read().await;
        let output = if arg.starts_with("swarm:") {
            let swarm_id = arg.strip_prefix("swarm:").unwrap_or("");
            let swarm_sessions: HashSet<String> = members
                .iter()
                .filter(|(_, m)| m.swarm_id.as_deref() == Some(swarm_id))
                .map(|(id, _)| id.clone())
                .collect();

            let mut out: Vec<serde_json::Value> = Vec::new();
            for (path, accesses) in touches.iter() {
                for access in accesses.iter() {
                    if swarm_sessions.contains(&access.session_id) {
                        let name = members
                            .get(&access.session_id)
                            .and_then(|m| m.friendly_name.clone());
                        let timestamp_unix = access
                            .absolute_time
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        out.push(serde_json::json!({
                            "path": path.to_string_lossy(),
                            "session_id": access.session_id,
                            "session_name": name,
                            "op": access.op.as_str(),
                            "summary": access.summary,
                            "age_secs": access.timestamp.elapsed().as_secs(),
                            "timestamp_unix": timestamp_unix,
                        }));
                    }
                }
            }
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string())
        } else {
            let path = PathBuf::from(arg);
            if let Some(accesses) = touches.get(&path) {
                let mut out: Vec<serde_json::Value> = Vec::new();
                for access in accesses.iter() {
                    let name = members
                        .get(&access.session_id)
                        .and_then(|m| m.friendly_name.clone());
                    let timestamp_unix = access
                        .absolute_time
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    out.push(serde_json::json!({
                        "session_id": access.session_id,
                        "session_name": name,
                        "op": access.op.as_str(),
                        "summary": access.summary,
                        "age_secs": access.timestamp.elapsed().as_secs(),
                        "timestamp_unix": timestamp_unix,
                    }));
                }
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string())
            } else {
                "[]".to_string()
            }
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:conflicts" {
        let touches = file_touch.snapshot().await;
        let members = swarm_state.members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (path, accesses) in touches.iter() {
            let unique_sessions: HashSet<_> = accesses.iter().map(|a| &a.session_id).collect();
            if unique_sessions.len() > 1 {
                let access_history: Vec<_> = accesses
                    .iter()
                    .map(|access| {
                        let name = members
                            .get(&access.session_id)
                            .and_then(|m| m.friendly_name.clone());
                        let timestamp_unix = access
                            .absolute_time
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        serde_json::json!({
                            "session_id": access.session_id,
                            "session_name": name,
                            "op": access.op.as_str(),
                            "summary": access.summary,
                            "age_secs": access.timestamp.elapsed().as_secs(),
                            "timestamp_unix": timestamp_unix,
                        })
                    })
                    .collect();
                out.push(serde_json::json!({
                    "path": path.to_string_lossy(),
                    "session_count": unique_sessions.len(),
                    "accesses": access_history,
                }));
            }
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd == "swarm:proposals" {
        let ctx = shared_context.read().await;
        let members = swarm_state.members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (swarm_id, swarm_ctx) in ctx.iter() {
            for (key, context) in swarm_ctx.iter() {
                if key.starts_with("plan_proposal:") {
                    let proposer_id = key.strip_prefix("plan_proposal:").unwrap_or("");
                    let proposer_name = members
                        .get(proposer_id)
                        .and_then(|m| m.friendly_name.clone());
                    let item_count = serde_json::from_str::<Vec<serde_json::Value>>(&context.value)
                        .map(|v| v.len())
                        .unwrap_or(0);
                    out.push(serde_json::json!({
                        "swarm_id": swarm_id,
                        "proposer_session": proposer_id,
                        "proposer_name": proposer_name,
                        "item_count": item_count,
                        "age_secs": context.created_at.elapsed().as_secs(),
                        "status": "pending",
                    }));
                }
            }
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:proposals:") {
        let arg = cmd.strip_prefix("swarm:proposals:").unwrap_or("").trim();
        let ctx = shared_context.read().await;
        let members = swarm_state.members.read().await;
        let output = if arg.starts_with("session_") {
            let proposal_key = format!("plan_proposal:{}", arg);
            let mut found_proposal: Option<String> = None;
            for (swarm_id, swarm_ctx) in ctx.iter() {
                if let Some(context) = swarm_ctx.get(&proposal_key) {
                    let proposer_name = members.get(arg).and_then(|m| m.friendly_name.clone());
                    let items: Vec<serde_json::Value> =
                        serde_json::from_str(&context.value).unwrap_or_default();
                    found_proposal = Some(
                        serde_json::json!({
                            "swarm_id": swarm_id,
                            "proposer_session": arg,
                            "proposer_name": proposer_name,
                            "status": "pending",
                            "age_secs": context.created_at.elapsed().as_secs(),
                            "items": items,
                        })
                        .to_string(),
                    );
                    break;
                }
            }
            found_proposal
                .ok_or_else(|| anyhow::anyhow!("No proposal found from session '{}'", arg))?
        } else {
            let mut out: Vec<serde_json::Value> = Vec::new();
            if let Some(swarm_ctx) = ctx.get(arg) {
                for (key, context) in swarm_ctx.iter() {
                    if key.starts_with("plan_proposal:") {
                        let proposer_id = key.strip_prefix("plan_proposal:").unwrap_or("");
                        let proposer_name = members
                            .get(proposer_id)
                            .and_then(|m| m.friendly_name.clone());
                        let items: Vec<serde_json::Value> =
                            serde_json::from_str(&context.value).unwrap_or_default();
                        out.push(serde_json::json!({
                            "proposer_session": proposer_id,
                            "proposer_name": proposer_name,
                            "status": "pending",
                            "age_secs": context.created_at.elapsed().as_secs(),
                            "items": items,
                        }));
                    }
                }
            }
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string())
        };
        return Ok(Some(output));
    }

    Ok(None)
}
