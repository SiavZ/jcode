// Purpose: Build the full server memory report across process, sessions, clients, swarms, background tasks, search index and embedder state.
// Invariants: Report estimated byte counts per server structure alongside the process memory snapshot.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state/memory.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/estimates.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-base/src/process_memory.rs
// └── external: serde_json [runtime]
use super::estimates::*;
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "server memory payload aggregates many live server structures into one debug snapshot"
)]
pub(super) async fn build_server_memory_payload(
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
) -> serde_json::Value {
    let process = crate::process_memory::snapshot_with_source("server:memory");
    let background_tasks = crate::background::global().list().await;
    let embedder_stats = crate::embedding::stats();
    let (search_index_count, search_index_entries, search_index_bytes) =
        crate::tool::session_search_index::cache_memory_stats();
    let embedding_model_available = crate::embedding::is_model_available();

    let sessions_guard = sessions.read().await;
    let mut locked_session_profiles: Vec<serde_json::Value> = Vec::new();
    let mut session_json_bytes = 0u64;
    let mut session_payload_text_bytes = 0u64;
    let mut session_message_count = 0u64;
    let mut session_provider_cache_json_bytes = 0u64;
    let mut session_tool_result_bytes = 0u64;
    let mut session_provider_cache_tool_result_bytes = 0u64;
    let mut session_large_blob_bytes = 0u64;
    let mut session_provider_cache_large_blob_bytes = 0u64;
    let mut locked_session_count = 0usize;
    let mut contended_session_count = 0usize;
    let mut compaction_memory = CompactionMemoryTotals::default();
    for (session_id, agent_arc) in sessions_guard.iter() {
        if let Ok(agent) = agent_arc.try_lock() {
            locked_session_count += 1;
            // The compact snapshot omits compaction capacity attribution. Read
            // the same session profile as agent:memory without its discarded
            // process, interrupt, and frozen-snapshot diagnostics.
            let session_profile = agent.session_for_split().debug_memory_profile();
            // Only profiles obtained through try_lock contribute. Capacity is
            // attribution, not serialized length or an estimate of RSS savings.
            compaction_memory.observe(session_id, &session_profile);
            let totals = &session_profile["totals"];
            let messages = &session_profile["messages"];
            let provider_cache = &session_profile["provider_messages_cache"];
            let json_bytes = totals
                .get("json_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let payload_bytes = totals
                .get("payload_text_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let message_count = messages
                .get("count")
                .and_then(|value| value.as_u64())
                .unwrap_or(0);
            let provider_cache_json_bytes = totals
                .get("provider_cache_json_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or_else(|| {
                    provider_cache
                        .get("json_bytes")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                });
            let tool_result_bytes = totals
                .get("canonical_tool_result_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or_else(|| {
                    messages
                        .get("memory")
                        .and_then(|value| value.get("tool_result_bytes"))
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                });
            let provider_cache_tool_result_bytes = totals
                .get("provider_cache_tool_result_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or_else(|| {
                    provider_cache
                        .get("memory")
                        .and_then(|value| value.get("tool_result_bytes"))
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                });
            let large_blob_bytes = totals
                .get("canonical_large_blob_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or_else(|| {
                    messages
                        .get("memory")
                        .and_then(|value| value.get("large_block_bytes"))
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                });
            let provider_cache_large_blob_bytes = totals
                .get("provider_cache_large_blob_bytes")
                .and_then(|value| value.as_u64())
                .unwrap_or_else(|| {
                    provider_cache
                        .get("memory")
                        .and_then(|value| value.get("large_block_bytes"))
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                });
            session_json_bytes += json_bytes;
            session_payload_text_bytes += payload_bytes;
            session_message_count += message_count;
            session_provider_cache_json_bytes += provider_cache_json_bytes;
            session_tool_result_bytes += tool_result_bytes;
            session_provider_cache_tool_result_bytes += provider_cache_tool_result_bytes;
            session_large_blob_bytes += large_blob_bytes;
            session_provider_cache_large_blob_bytes += provider_cache_large_blob_bytes;
            locked_session_profiles.push(serde_json::json!({
                "session_id": session_id,
                "provider": agent.provider_name(),
                "model": agent.provider_model(),
                "messages": message_count,
                "json_bytes": json_bytes,
                "payload_text_bytes": payload_bytes,
                "provider_cache_json_bytes": provider_cache_json_bytes,
                "tool_result_bytes": tool_result_bytes,
                "provider_cache_tool_result_bytes": provider_cache_tool_result_bytes,
                "large_blob_bytes": large_blob_bytes,
                "provider_cache_large_blob_bytes": provider_cache_large_blob_bytes,
                "working_dir": agent.working_dir(),
            }));
        } else {
            contended_session_count += 1;
        }
    }
    drop(sessions_guard);

    locked_session_profiles.sort_by(|left, right| {
        right["json_bytes"]
            .as_u64()
            .unwrap_or(0)
            .cmp(&left["json_bytes"].as_u64().unwrap_or(0))
    });
    let top_sessions: Vec<serde_json::Value> =
        locked_session_profiles.into_iter().take(12).collect();

    let connections = client_connections.read().await;
    let client_connection_estimate_bytes: usize = connections
        .values()
        .map(estimate_client_connection_bytes)
        .sum();
    let connected_client_count = connections.len();
    drop(connections);

    let debug_state = client_debug_state.read().await;
    let debug_clients_count = debug_state.clients.len();
    let debug_client_id_bytes: usize = debug_state.clients.keys().map(|id| id.len()).sum();
    drop(debug_state);

    let members = swarm_members.read().await;
    let swarm_member_estimate_bytes: usize =
        members.values().map(estimate_swarm_member_bytes).sum();
    let swarm_status_counts =
        summarize_status_counts(members.values().map(|member| member.status.as_str()));
    let swarm_member_count = members.len();
    drop(members);

    let swarms = swarms_by_id.read().await;
    let swarm_membership_count: usize = swarms.values().map(|set| set.len()).sum();
    let swarms_estimate_bytes: usize = swarms
        .iter()
        .map(|(swarm_id, members)| {
            swarm_id.len() + members.iter().map(|sid| sid.len()).sum::<usize>()
        })
        .sum();
    let swarm_count = swarms.len();
    drop(swarms);

    let context = shared_context.read().await;
    let shared_context_entry_count: usize = context.values().map(|entries| entries.len()).sum();
    let shared_context_estimate_bytes: usize = context
        .values()
        .flat_map(|entries| entries.values())
        .map(estimate_shared_context_bytes)
        .sum();
    let shared_context_swarm_count = context.len();
    drop(context);

    let plans = swarm_plans.read().await;
    let swarm_plan_count = plans.len();
    let swarm_plan_item_count: usize = plans.values().map(|plan| plan.items.len()).sum();
    let swarm_plan_estimate_bytes: usize = plans
        .iter()
        .map(|(swarm_id, plan)| {
            swarm_id.len()
                + crate::process_memory::estimate_json_bytes(&plan.items)
                + plan.participants.iter().map(|sid| sid.len()).sum::<usize>()
        })
        .sum();
    drop(plans);

    let coordinators = swarm_coordinators.read().await;
    let swarm_coordinator_count = coordinators.len();
    let swarm_coordinator_bytes: usize = coordinators
        .iter()
        .map(|(swarm_id, session_id)| swarm_id.len() + session_id.len())
        .sum();
    drop(coordinators);

    let touches = file_touch.snapshot().await;
    let file_touch_path_count = touches.len();
    let file_touch_entry_count: usize = touches.values().map(|entries| entries.len()).sum();
    let file_touch_estimate_bytes: usize = touches
        .iter()
        .map(|(path, entries)| {
            path_len(path)
                + entries
                    .iter()
                    .map(estimate_file_access_bytes)
                    .sum::<usize>()
        })
        .sum();
    drop(touches);

    let touched_by_session = file_touch.reverse_snapshot().await;
    let touched_session_count = touched_by_session.len();
    let touched_session_estimate_bytes: usize = touched_by_session
        .iter()
        .map(|(session_id, paths)| {
            session_id.len() + paths.iter().map(|path| path_len(path)).sum::<usize>()
        })
        .sum();
    drop(touched_by_session);

    let subscriptions = channel_subscriptions.read().await;
    let subscription_swarm_count = subscriptions.len();
    let subscription_channel_count: usize = subscriptions.values().map(|map| map.len()).sum();
    let subscription_member_count: usize = subscriptions
        .values()
        .flat_map(|channels| channels.values())
        .map(|members| members.len())
        .sum();
    let subscription_estimate_bytes: usize = subscriptions
        .iter()
        .map(|(swarm_id, channels)| {
            swarm_id.len()
                + channels
                    .iter()
                    .map(|(channel, members)| {
                        channel.len() + members.iter().map(|sid| sid.len()).sum::<usize>()
                    })
                    .sum::<usize>()
        })
        .sum();
    drop(subscriptions);

    let subscriptions_by_session = channel_subscriptions_by_session.read().await;
    let subscriptions_by_session_count = subscriptions_by_session.len();
    let subscriptions_by_session_estimate_bytes: usize = subscriptions_by_session
        .iter()
        .map(|(session_id, swarms)| {
            session_id.len()
                + swarms
                    .iter()
                    .map(|(swarm_id, channels)| {
                        swarm_id.len() + channels.iter().map(|channel| channel.len()).sum::<usize>()
                    })
                    .sum::<usize>()
        })
        .sum();
    drop(subscriptions_by_session);

    let jobs = debug_jobs.read().await;
    let debug_job_count = jobs.len();
    let debug_job_estimate_bytes: usize = jobs.values().map(estimate_debug_job_bytes).sum();
    let debug_job_output_bytes: usize = jobs
        .values()
        .map(|job| job.output.as_ref().map(|value| value.len()).unwrap_or(0))
        .sum();
    drop(jobs);

    let events = event_history.read().await;
    let event_history_count = events.len();
    let event_history_estimate_bytes: usize = events.iter().map(estimate_swarm_event_bytes).sum();
    drop(events);

    let shutdown = shutdown_signals.read().await;
    let shutdown_signal_count = shutdown.len();
    let shutdown_signal_bytes: usize = shutdown.keys().map(|sid| sid.len()).sum();
    drop(shutdown);

    let soft_queues = soft_interrupt_queues.read().await;
    let mut soft_interrupt_session_count = soft_queues.len();
    let mut soft_interrupt_count = 0usize;
    let mut soft_interrupt_text_bytes = 0usize;
    for queue in soft_queues.values() {
        if let Ok(queue) = queue.lock() {
            soft_interrupt_count += queue.len();
            soft_interrupt_text_bytes += queue.iter().map(|item| item.content.len()).sum::<usize>();
        }
    }
    if soft_interrupt_session_count == 0 && soft_interrupt_count > 0 {
        soft_interrupt_session_count = 1;
    }
    drop(soft_queues);

    let background_task_count = background_tasks.len();
    let background_task_json_bytes: usize = background_tasks
        .iter()
        .map(crate::process_memory::estimate_json_bytes)
        .sum();

    serde_json::json!({
        "server": {
            "id": server_identity.id,
            "name": server_identity.name,
            "icon": server_identity.icon,
            "version": server_identity.version,
            "git_hash": server_identity.git_hash,
            "uptime_secs": server_start_time.elapsed().as_secs(),
        },
        "process": process,
        "history": crate::process_memory::history(128),
        "clients": {
            "connected_clients": connected_client_count,
            "debug_clients": debug_clients_count,
            "connection_estimate_bytes": client_connection_estimate_bytes,
            "debug_client_id_bytes": debug_client_id_bytes,
        },
        "sessions": {
            "live_count": locked_session_count + contended_session_count,
            "locked_count": locked_session_count,
            "contended_count": contended_session_count,
            "total_message_count": session_message_count,
            "total_json_bytes": session_json_bytes,
            "total_payload_text_bytes": session_payload_text_bytes,
            "total_provider_cache_json_bytes": session_provider_cache_json_bytes,
            "total_tool_result_bytes": session_tool_result_bytes,
            "total_provider_cache_tool_result_bytes": session_provider_cache_tool_result_bytes,
            "total_large_blob_bytes": session_large_blob_bytes,
            "total_provider_cache_large_blob_bytes": session_provider_cache_large_blob_bytes,
            "compaction": compaction_memory.into_json(),
            "top_by_json_bytes": top_sessions,
        },
        "swarm": {
            "member_count": swarm_member_count,
            "status_counts": swarm_status_counts,
            "member_estimate_bytes": swarm_member_estimate_bytes,
            "swarm_count": swarm_count,
            "swarm_membership_count": swarm_membership_count,
            "swarms_estimate_bytes": swarms_estimate_bytes,
            "shared_context_swarm_count": shared_context_swarm_count,
            "shared_context_entry_count": shared_context_entry_count,
            "shared_context_estimate_bytes": shared_context_estimate_bytes,
            "plan_count": swarm_plan_count,
            "plan_item_count": swarm_plan_item_count,
            "plan_estimate_bytes": swarm_plan_estimate_bytes,
            "coordinator_count": swarm_coordinator_count,
            "coordinator_estimate_bytes": swarm_coordinator_bytes,
        },
        "file_tracking": {
            "paths_with_touches": file_touch_path_count,
            "touch_entries": file_touch_entry_count,
            "touch_estimate_bytes": file_touch_estimate_bytes,
            "files_touched_by_session_count": touched_session_count,
            "files_touched_by_session_estimate_bytes": touched_session_estimate_bytes,
        },
        "channels": {
            "subscription_swarms": subscription_swarm_count,
            "subscription_channels": subscription_channel_count,
            "subscription_memberships": subscription_member_count,
            "subscription_estimate_bytes": subscription_estimate_bytes,
            "subscriptions_by_session_count": subscriptions_by_session_count,
            "subscriptions_by_session_estimate_bytes": subscriptions_by_session_estimate_bytes,
        },
        "debug": {
            "job_count": debug_job_count,
            "job_estimate_bytes": debug_job_estimate_bytes,
            "job_output_bytes": debug_job_output_bytes,
            "event_history_count": event_history_count,
            "event_history_estimate_bytes": event_history_estimate_bytes,
            "shutdown_signal_count": shutdown_signal_count,
            "shutdown_signal_bytes": shutdown_signal_bytes,
        },
        "interrupts": {
            "queue_sessions": soft_interrupt_session_count,
            "pending_interrupts": soft_interrupt_count,
            "pending_interrupt_text_bytes": soft_interrupt_text_bytes,
        },
        "background": {
            "task_count": background_task_count,
            "tasks_json_bytes": background_task_json_bytes,
        },
        "embeddings": {
            "model_available": embedding_model_available,
            "loaded": embedder_stats.loaded,
            "load_count": embedder_stats.load_count,
            "unload_count": embedder_stats.unload_count,
            "embed_calls": embedder_stats.embed_calls,
            "embed_failures": embedder_stats.embed_failures,
            "total_embed_ms": embedder_stats.total_embed_ms,
            "avg_embed_ms": embedder_stats.avg_embed_ms,
            "idle_secs": embedder_stats.idle_secs,
            "loaded_secs": embedder_stats.loaded_secs,
            "cache_hits": embedder_stats.cache_hits,
            "cache_size": embedder_stats.cache_size,
        },
        "session_search_index": {
            "index_count": search_index_count,
            "entry_count": search_index_entries,
            "approx_resident_bytes": search_index_bytes,
        }
    })
}
