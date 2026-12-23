// Purpose: Resolve an explicit assignment or select the next runnable task and optionally spawn a worker.
// Invariants: Release preclaimed targets after dispatch and retain replay protection for direct client retries.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/assignment_targets.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-plan/src/model.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_blocked.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_busy_skip.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_double.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_less_loaded.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_dependency.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_metadata.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_ready_agent.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_task.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/client_attached_dispatch.rs
use super::*;
use crate::server::state::send_event_to_targets;

#[expect(
    clippy::too_many_arguments,
    reason = "task assignment coordinates sessions, interrupts, connections, swarm plan state, and event history"
)]
pub(in crate::server) async fn handle_comm_assign_task(
    id: u64,
    req_session_id: String,
    target_session: Option<String>,
    task_id: Option<String>,
    message: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    soft_interrupt_queues: &crate::server::SessionInterruptQueues,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    handle_comm_assign_task_with_mode(
        id,
        req_session_id,
        target_session,
        task_id,
        message,
        AssignDedupMode::ReplayFinal,
        client_event_tx,
        sessions,
        soft_interrupt_queues,
        client_connections,
        swarm_members,
        swarms_by_id,
        swarm_plans,
        swarm_coordinators,
        event_history,
        event_counter,
        swarm_event_tx,
        swarm_mutation_runtime,
    )
    .await;
}

#[expect(
    clippy::too_many_arguments,
    reason = "assign_next reuses task assignment orchestration and forwards the same runtime dependencies"
)]
pub(in crate::server) async fn handle_comm_assign_next(
    id: u64,
    req_session_id: String,
    target_session: Option<String>,
    working_dir: Option<String>,
    prefer_spawn: Option<bool>,
    spawn_if_needed: Option<bool>,
    message: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    sessions: &SessionAgents,
    global_session_id: &Arc<RwLock<String>>,
    provider_template: &Arc<dyn crate::provider::Provider>,
    soft_interrupt_queues: &crate::server::SessionInterruptQueues,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    swarm_plans: &Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: &Arc<RwLock<HashMap<String, String>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
    mcp_pool: &Arc<crate::mcp::SharedMcpPool>,
    swarm_mutation_runtime: &SwarmMutationRuntime,
) {
    if target_session.is_none() {
        let swarm_id = match require_plan_driver_swarm(
            id,
            &req_session_id,
            "Only the coordinator can assign tasks.",
            client_event_tx,
            swarm_members,
            swarm_plans,
            swarm_coordinators,
        )
        .await
        {
            Some(swarm_id) => swarm_id,
            None => return,
        };

        let Some(selected_task_id) =
            next_runnable_task_id_reclaiming_stranded(&swarm_id, swarm_plans, swarm_members).await
        else {
            send_event_to_targets(
                [client_event_tx],
                ServerEvent::Error {
                    id,
                    message: "No runnable unassigned tasks are available in the swarm plan"
                        .to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
            );
            return;
        };

        let preferred_target = resolve_assignment_target_for_task(
            &req_session_id,
            &swarm_id,
            &selected_task_id,
            None,
            swarm_members,
            swarm_plans,
        )
        .await;

        if (prefer_spawn.unwrap_or(false) || spawn_if_needed.unwrap_or(false))
            && (prefer_spawn.unwrap_or(false) || preferred_target.is_err())
        {
            // A prefer_spawn run can reach here holding a claimed reuse target
            // it will never use; free it for concurrent picks.
            if let Ok(unused_target) = &preferred_target {
                release_auto_assign_claim(&swarm_id, unused_target);
            }
            match crate::server::comm_session::spawn_swarm_agent(
                &req_session_id,
                &swarm_id,
                None,
                working_dir.clone(),
                None,
                None,
                model.clone(),
                effort.clone(),
                None,
                None,
                sessions,
                global_session_id,
                provider_template,
                swarm_members,
                swarms_by_id,
                swarm_coordinators,
                swarm_plans,
                event_history,
                event_counter,
                swarm_event_tx,
                mcp_pool,
                soft_interrupt_queues,
                client_connections,
            )
            .await
            {
                Ok(spawned_session) => {
                    handle_comm_assign_task(
                        id,
                        req_session_id,
                        Some(spawned_session),
                        Some(selected_task_id),
                        message,
                        client_event_tx,
                        sessions,
                        soft_interrupt_queues,
                        client_connections,
                        swarm_members,
                        swarms_by_id,
                        swarm_plans,
                        swarm_coordinators,
                        event_history,
                        event_counter,
                        swarm_event_tx,
                        swarm_mutation_runtime,
                    )
                    .await;
                    return;
                }
                Err(error) => {
                    send_event_to_targets(
                        [client_event_tx],
                        ServerEvent::Error {
                            id,
                            message: format!("Failed to spawn preferred worker: {error}"),
                            retry_after_secs: None,
                            server_resumes: false,
                        },
                    );
                    return;
                }
            }
        }

        match preferred_target {
            Ok(target_session) => {
                handle_comm_assign_task(
                    id,
                    req_session_id,
                    Some(target_session.clone()),
                    Some(selected_task_id),
                    message,
                    client_event_tx,
                    sessions,
                    soft_interrupt_queues,
                    client_connections,
                    swarm_members,
                    swarms_by_id,
                    swarm_plans,
                    swarm_coordinators,
                    event_history,
                    event_counter,
                    swarm_event_tx,
                    swarm_mutation_runtime,
                )
                .await;
                // The pick was claimed at resolve time; by now the assignment
                // either landed in the plan (busy via assignment_loads) or was
                // rejected, so the in-flight claim is spent either way.
                release_auto_assign_claim(&swarm_id, &target_session);
            }
            Err(message) => {
                send_event_to_targets(
                    [client_event_tx],
                    ServerEvent::Error {
                        id,
                        message,
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                );
            }
        }
        return;
    }

    handle_comm_assign_task(
        id,
        req_session_id,
        target_session,
        None,
        message,
        client_event_tx,
        sessions,
        soft_interrupt_queues,
        client_connections,
        swarm_members,
        swarms_by_id,
        swarm_plans,
        swarm_coordinators,
        event_history,
        event_counter,
        swarm_event_tx,
        swarm_mutation_runtime,
    )
    .await;
}
