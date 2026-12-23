// Purpose: Serve session, task, process memory, embedding and connection reports to debug clients.
// Invariants: Separate lightweight incident reporting from full memory accounting and pass unknown commands to later handlers.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/debug_server_sessions.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-base/src/memory_judge_metrics.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// └── crates/jcode-app-core/src/server/debug_server_state.rs
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "server-state debug command inspects many shared server structures in one snapshot"
)]
pub(in crate::server) async fn maybe_handle_server_state_command(
    cmd: &str,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_debug_state: &Arc<RwLock<ClientDebugState>>,
    server_identity: &ServerIdentity,
    server_start_time: Instant,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    shared_context: &Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    file_touch: &FileTouchService,
    channel_subscriptions: &ChannelSubscriptions,
    channel_subscriptions_by_session: &ChannelSubscriptions,
    debug_jobs: &Arc<RwLock<HashMap<String, DebugJob>>>,
    event_history: &Arc<RwLock<VecDeque<SwarmEvent>>>,
    shutdown_signals: &Arc<RwLock<HashMap<String, jcode_agent_runtime::InterruptSignal>>>,
    soft_interrupt_queues: &SessionInterruptQueues,
) -> Result<Option<String>> {
    if cmd == "sessions" {
        let (connected_agents, members) =
            connected_session_snapshot(sessions, client_connections, swarm_members).await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for (sid, agent_arc) in &connected_agents {
            out.push(session_rows::session_row(
                sessions,
                sid,
                agent_arc,
                members.get(sid),
                server_identity,
            ));
        }
        return Ok(Some(
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd == "background" || cmd == "background:tasks" {
        let tasks = crate::background::global().list().await;
        return Ok(Some(
            serde_json::json!({
                "count": tasks.len(),
                "tasks": tasks,
            })
            .to_string(),
        ));
    }

    if cmd == "memory-incident" || cmd == "server:memory-incident" {
        let payload = build_server_memory_incident_payload(
            sessions,
            client_connections,
            swarm_members,
            server_identity,
            server_start_time,
        )
        .await;
        return Ok(Some(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "memory" || cmd == "server:memory" {
        let payload = build_server_memory_payload(
            sessions,
            client_connections,
            swarm_members,
            client_debug_state,
            server_identity,
            server_start_time,
            swarms_by_id,
            shared_context,
            swarm_plans,
            swarm_coordinators,
            file_touch,
            channel_subscriptions,
            channel_subscriptions_by_session,
            debug_jobs,
            event_history,
            shutdown_signals,
            soft_interrupt_queues,
        )
        .await;
        return Ok(Some(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "memory-history" || cmd == "server:memory-history" {
        return Ok(Some(
            serde_json::to_string_pretty(&crate::process_memory::history(256))
                .unwrap_or_else(|_| "[]".to_string()),
        ));
    }

    if cmd == "memory-judge" || cmd == "memory:judge" || cmd == "server:memory-judge" {
        // Attribution of no-LLM memory-mode conversions: how often a surfacing
        // turn ran the LLM judge vs converted (intended opt-out/cadence vs the
        // degradations we drive to zero). See `memory_judge_metrics`.
        return Ok(Some(
            serde_json::to_string_pretty(&jcode_base::memory_judge_metrics::snapshot())
                .unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "embeddings" || cmd == "embeddings:stats" {
        return Ok(Some(
            serde_json::to_string_pretty(&crate::embedding::stats())
                .unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "embeddings:load" {
        let result = crate::embedding::get_embedder();
        let payload = match result {
            Ok(_) => serde_json::json!({
                "status": "loaded",
                "embeddings": crate::embedding::stats(),
            }),
            Err(err) => serde_json::json!({
                "status": "error",
                "error": err.to_string(),
                "embeddings": crate::embedding::stats(),
            }),
        };
        return Ok(Some(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "embeddings:unload" {
        let unloaded = crate::embedding::unload_now();
        let payload = serde_json::json!({
            "status": if unloaded { "unloaded" } else { "noop" },
            "embeddings": crate::embedding::stats(),
        });
        return Ok(Some(
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string()),
        ));
    }

    if cmd == "info" || cmd == "server:info" {
        let uptime_secs = server_start_time.elapsed().as_secs();
        let live_session_ids: HashSet<String> = sessions.read().await.keys().cloned().collect();
        let session_count = live_session_ids.len();
        let spawned_swarm_agent_count = {
            let members = swarm_members.read().await;
            count_live_spawned_swarm_agents(
                &live_session_ids,
                members
                    .values()
                    .filter(|member| member.report_back_to_session_id.is_some())
                    .map(|member| &member.session_id),
            )
        };
        let (member_count, live_swarm_member_count) = {
            let members = swarm_members.read().await;
            (
                members.len(),
                members
                    .keys()
                    .filter(|session_id| live_session_ids.contains(*session_id))
                    .count(),
            )
        };
        let swarm_count = swarms_by_id.read().await.len();
        let has_update = super::super::server_has_newer_binary();
        return Ok(Some(
            serde_json::json!({
                "id": server_identity.id,
                "name": server_identity.name,
                "icon": server_identity.icon,
                "version": server_identity.version,
                "git_hash": server_identity.git_hash,
                "uptime_secs": uptime_secs,
                "session_count": session_count,
                "spawned_swarm_agent_count": spawned_swarm_agent_count,
                "swarm_member_count": member_count,
                "live_swarm_member_count": live_swarm_member_count,
                "swarm_count": swarm_count,
                "has_update": has_update,
                "debug_control_enabled": super::super::debug_control_allowed(),
            })
            .to_string(),
        ));
    }

    if cmd == "clients:map" || cmd == "clients:mapping" {
        let connections = client_connections.read().await;
        let members = swarm_members.read().await;
        let mut out: Vec<serde_json::Value> = Vec::new();
        for info in connections.values() {
            let member = members.get(&info.session_id);
            out.push(serde_json::json!({
                "client_id": info.client_id,
                "session_id": info.session_id,
                "friendly_name": member.and_then(|m| m.friendly_name.clone()),
                "working_dir": member.and_then(|m| m.working_dir.clone()),
                "swarm_id": member.and_then(|m| m.swarm_id.clone()),
                "status": member.map(|m| m.status.clone()),
                "detail": member.and_then(|m| m.detail.clone()),
                "connected_secs_ago": info.connected_at.elapsed().as_secs(),
                "last_seen_secs_ago": info.last_seen.elapsed().as_secs(),
            }));
        }
        return Ok(Some(
            serde_json::json!({
                "count": out.len(),
                "clients": out,
            })
            .to_string(),
        ));
    }

    if cmd == "clients" {
        let debug_state = client_debug_state.read().await;
        let client_ids: Vec<&String> = debug_state.clients.keys().collect();
        return Ok(Some(
            serde_json::json!({
                "count": debug_state.clients.len(),
                "active_id": debug_state.active_id,
                "client_ids": client_ids,
            })
            .to_string(),
        ));
    }

    Ok(None)
}
