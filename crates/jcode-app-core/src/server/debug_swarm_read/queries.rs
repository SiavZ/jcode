// Purpose: Inspect swarm ownership, roles, channels, plans, session state and pending interrupts.
// Invariants: Check indexed sessions against current membership and avoid waiting for a busy agent when inspecting session state.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/plan.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// └── crates/jcode-app-core/src/server/debug_swarm_read.rs
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "swarm read debug commands inspect sessions, swarm state, shared context, plans, channels, and file touches together"
)]
pub(in crate::server) async fn maybe_handle_swarm_read_command(
    cmd: &str,
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    shared_context: &Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    file_touch: &FileTouchService,
    channel_subscriptions: &ChannelSubscriptions,
    server_identity: &ServerIdentity,
) -> Result<Option<String>> {
    let swarm_state = SwarmState {
        members: Arc::clone(swarm_members),
        swarms_by_id: Arc::clone(swarms_by_id),
        plans: Arc::clone(swarm_plans),
        coordinators: Arc::clone(swarm_coordinators),
    };

    if cmd == "swarm" || cmd == "swarm_status" || cmd == "swarm:members" {
        return Ok(Some(
            member_rows(sessions, swarm_members, server_identity).await,
        ));
    }

    if cmd == "swarm:list" {
        let swarms = swarms_by_id.read().await;
        let coordinators = swarm_coordinators.read().await;
        let members = swarm_members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (swarm_id, session_ids) in swarms.iter() {
            // Issue #1650: the swarm index can lag the member records. A member
            // belongs to exactly the swarm its own record names, so never report
            // a session under a swarm it has moved away from.
            let mut owned_session_ids: Vec<&String> = session_ids
                .iter()
                .filter(|session_id| {
                    members
                        .get(*session_id)
                        .is_some_and(|member| member.swarm_id.as_deref() == Some(swarm_id))
                })
                .collect();
            owned_session_ids.sort();
            let stale_session_ids: Vec<&String> = {
                let mut stale: Vec<&String> = session_ids
                    .iter()
                    .filter(|session_id| !owned_session_ids.contains(session_id))
                    .collect();
                stale.sort();
                stale
            };
            let coordinator = coordinators.get(swarm_id);
            let coordinator_name =
                coordinator.and_then(|cid| members.get(cid).and_then(|m| m.friendly_name.clone()));
            let mut status_counts: HashMap<String, usize> = HashMap::new();
            let mut headless_count = 0usize;
            let mut attached_member_count = 0usize;
            let mut live_attachment_count = 0usize;
            let member_details: Vec<serde_json::Value> = owned_session_ids
                .iter()
                .filter_map(|session_id| members.get(*session_id))
                .map(|member| {
                    *status_counts.entry(member.status.clone()).or_default() += 1;
                    if member.is_headless {
                        headless_count += 1;
                    }
                    if !member.event_txs.is_empty() {
                        attached_member_count += 1;
                    }
                    live_attachment_count += member.event_txs.len();
                    serde_json::json!({
                        "session_id": member.session_id,
                        "friendly_name": member.friendly_name,
                        "status": member.status,
                        "detail": member.detail,
                        "role": member.role,
                        "is_headless": member.is_headless,
                        "live_attachments": member.event_txs.len(),
                    })
                })
                .collect();
            out.push(serde_json::json!({
                "swarm_id": swarm_id,
                "member_count": owned_session_ids.len(),
                "members": owned_session_ids,
                "stale_index_members": stale_session_ids,
                "coordinator": coordinator,
                "coordinator_name": coordinator_name,
                "headless_count": headless_count,
                "attached_member_count": attached_member_count,
                "live_attachment_count": live_attachment_count,
                "status_counts": status_counts,
                "member_details": member_details,
            }));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd == "swarm:coordinators" {
        let coordinators = swarm_coordinators.read().await;
        let members = swarm_members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (swarm_id, session_id) in coordinators.iter() {
            let name = members
                .get(session_id)
                .and_then(|m| m.friendly_name.clone());
            out.push(serde_json::json!({
                "swarm_id": swarm_id,
                "coordinator_session": session_id,
                "coordinator_name": name,
            }));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:coordinator:") {
        let swarm_id = cmd.strip_prefix("swarm:coordinator:").unwrap_or("").trim();
        let coordinators = swarm_coordinators.read().await;
        let members = swarm_members.read().await;
        let output = if let Some(session_id) = coordinators.get(swarm_id) {
            let name = members
                .get(session_id)
                .and_then(|m| m.friendly_name.clone());
            serde_json::json!({
                "swarm_id": swarm_id,
                "coordinator_session": session_id,
                "coordinator_name": name,
            })
            .to_string()
        } else {
            return Err(anyhow::anyhow!("No coordinator for swarm '{}'", swarm_id));
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:roles" {
        let members = swarm_members.read().await;
        let coordinators = swarm_coordinators.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (sid, member) in members.iter() {
            let is_coordinator = member
                .swarm_id
                .as_ref()
                .map(|swid| coordinators.get(swid).map(|c| c == sid).unwrap_or(false))
                .unwrap_or(false);
            out.push(serde_json::json!({
                "session_id": sid,
                "friendly_name": member.friendly_name,
                "role": member.role,
                "swarm_id": member.swarm_id,
                "status": member.status,
                "is_coordinator": is_coordinator,
            }));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd == "swarm:channels" {
        let subs = channel_subscriptions.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for swarm_id in subs.keys() {
            let channels = list_channels_for_swarm(swarm_id, channel_subscriptions).await;
            let mut channel_data: Vec<serde_json::Value> = Vec::new();
            for (channel, member_count) in channels {
                channel_data.push(serde_json::json!({
                    "channel": channel,
                    "count": member_count,
                }));
            }
            out.push(serde_json::json!({
                "swarm_id": swarm_id,
                "channels": channel_data,
            }));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if let Some(output) = workspace::inspect(cmd, &swarm_state, shared_context, file_touch).await? {
        return Ok(Some(output));
    }

    if cmd.starts_with("swarm:info:") {
        let swarm_id = cmd.strip_prefix("swarm:info:").unwrap_or("").trim();
        let swarms = swarms_by_id.read().await;
        let coordinators = swarm_coordinators.read().await;
        let members = swarm_members.read().await;
        let plans = swarm_plans.read().await;
        let ctx = shared_context.read().await;
        let touches = file_touch.snapshot().await;

        let output = if let Some(session_ids) = swarms.get(swarm_id) {
            let coordinator = coordinators.get(swarm_id);
            let coordinator_name =
                coordinator.and_then(|cid| members.get(cid).and_then(|m| m.friendly_name.clone()));

            let member_details: Vec<_> = session_ids
                .iter()
                .filter_map(|sid| {
                    members
                        .get(sid)
                        .filter(|m| m.swarm_id.as_deref() == Some(swarm_id))
                        .map(|m| {
                            serde_json::json!({
                                "session_id": m.session_id,
                                "friendly_name": m.friendly_name,
                                "status": m.status,
                                "detail": m.detail,
                                "working_dir": m.working_dir,
                            })
                        })
                })
                .collect();

            let plan = plans
                .get(swarm_id)
                .map(|vp| {
                    serde_json::json!({
                        "items": &vp.items,
                        "task_progress": &vp.task_progress,
                        "version": vp.version,
                    })
                })
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "items": [],
                        "task_progress": {},
                        "version": 0,
                    })
                });

            let context_keys: Vec<_> = ctx
                .get(swarm_id)
                .map_or_else(Vec::new, |entries| entries.keys().cloned().collect());

            let conflicts: Vec<_> = touches
                .iter()
                .filter_map(|(path, accesses)| {
                    let swarm_accesses: Vec<_> = accesses
                        .iter()
                        .filter(|a| session_ids.contains(&a.session_id))
                        .collect();
                    let unique: HashSet<_> = swarm_accesses.iter().map(|a| &a.session_id).collect();
                    if unique.len() > 1 {
                        Some(path.to_string_lossy().to_string())
                    } else {
                        None
                    }
                })
                .collect();

            serde_json::json!({
                "swarm_id": swarm_id,
                "member_count": session_ids.len(),
                "members": member_details,
                "coordinator": coordinator,
                "coordinator_name": coordinator_name,
                "plan": plan,
                "context_keys": context_keys,
                "conflict_files": conflicts,
            })
            .to_string()
        } else {
            return Err(anyhow::anyhow!("No swarm with id '{}'", swarm_id));
        };
        return Ok(Some(output));
    }

    if cmd.starts_with("swarm:session:") {
        let target_session = cmd.strip_prefix("swarm:session:").unwrap_or("").trim();
        if target_session.is_empty() {
            return Err(anyhow::anyhow!("swarm:session requires a session_id"));
        }
        let sessions_guard = sessions.read().await;
        let members = swarm_members.read().await;

        let output = if let Some(agent_arc) = sessions_guard.get(target_session) {
            let member_info = members.get(target_session);
            let agent_state = if let Ok(agent) = agent_arc.try_lock() {
                Some(serde_json::json!({
                    "provider": agent.provider_name(),
                    "model": agent.provider_model(),
                    "message_count": agent.message_count(),
                    "pending_alert_count": agent.pending_alert_count(),
                    "pending_alerts": agent.pending_alerts_preview(),
                    "soft_interrupt_count": agent.soft_interrupt_count(),
                    "soft_interrupts": agent.soft_interrupts_preview(),
                    "has_urgent_interrupt": agent.has_urgent_interrupt(),
                    "last_usage": agent.last_usage(),
                }))
            } else {
                None
            };

            let is_processing = member_info
                .map(|m| m.status == "running")
                .unwrap_or(agent_state.is_none());

            serde_json::json!({
                "session_id": target_session,
                "friendly_name": member_info.and_then(|m| m.friendly_name.clone()),
                "swarm_id": member_info.and_then(|m| m.swarm_id.clone()),
                "status": member_info.map(|m| m.status.clone()),
                "detail": member_info.and_then(|m| m.detail.clone()),
                "joined_secs_ago": member_info.map(|m| m.joined_at.elapsed().as_secs()),
                "status_changed_secs_ago": member_info.map(|m| m.last_status_change.elapsed().as_secs()),
                "is_processing": is_processing,
                "agent_state": agent_state,
            })
            .to_string()
        } else {
            return Err(anyhow::anyhow!("Unknown session '{}'", target_session));
        };
        return Ok(Some(output));
    }

    if cmd == "swarm:interrupts" {
        let sessions_guard = sessions.read().await;
        let members = swarm_members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();

        for (session_id, agent_arc) in sessions_guard.iter() {
            if let Ok(agent) = agent_arc.try_lock() {
                let alert_count = agent.pending_alert_count();
                let interrupt_count = agent.soft_interrupt_count();

                if alert_count > 0 || interrupt_count > 0 {
                    let name = members
                        .get(session_id)
                        .and_then(|m| m.friendly_name.clone());
                    out.push(serde_json::json!({
                        "session_id": session_id,
                        "session_name": name,
                        "pending_alert_count": alert_count,
                        "pending_alerts": agent.pending_alerts_preview(),
                        "soft_interrupt_count": interrupt_count,
                        "soft_interrupts": agent.soft_interrupts_preview(),
                        "has_urgent": agent.has_urgent_interrupt(),
                    }));
                }
            }
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd.starts_with("swarm:id:") {
        return swarm_identity(cmd);
    }

    Ok(None)
}
