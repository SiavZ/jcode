// Purpose: Decode debug socket requests, reserve activity and route authorized commands to the appropriate handler.
// Invariants: Allow only validated transfer commands when general control is disabled and keep passive streams outside the activity gate.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/ambient_runner.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug_ambient.rs
// ├── crates/jcode-app-core/src/server/debug_client_forward.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/commands.rs
// ├── crates/jcode-app-core/src/server/debug_events.rs
// ├── crates/jcode-app-core/src/server/debug_help.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/commands.rs
// ├── crates/jcode-app-core/src/server/debug_session_admin.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write/messages.rs
// ├── crates/jcode-app-core/src/server/debug_testers.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/session_connections.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_activity.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug/connection.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// └── crates/jcode-app-core/src/server/debug_tests.rs
use super::super::debug_ambient::maybe_handle_ambient_command;
use super::super::debug_command_exec::{
    DebugInterruptContext, execute_debug_command, resolve_debug_session,
};
use super::super::debug_events::{
    maybe_handle_event_query_command, maybe_handle_event_subscription_command,
};
use super::super::debug_help::{debug_help_text, parse_namespaced_command, swarm_debug_help_text};
use super::super::debug_jobs::{DebugJob, maybe_handle_job_command};
use super::super::debug_server_state::maybe_handle_server_state_command;
use super::super::debug_session_admin::maybe_handle_session_admin_command;
use super::super::debug_swarm_read::maybe_handle_swarm_read_command;
use super::super::debug_swarm_write::{DebugSwarmWriteContext, maybe_handle_swarm_write_command};
use super::super::debug_testers::execute_tester_command;
use super::super::{
    FileTouchService, ServerIdentity, SharedContext, SwarmEvent, SwarmMember, VersionedPlan,
    debug_control_allowed,
};
use super::{
    ClientConnectionInfo, ClientDebugState, client_forward, debug_command_authorized,
    forward_voice_activity, inject_transcript, is_event_subscription_command, model_choice,
};
use crate::ambient_runner::AmbientRunnerHandle;
use crate::protocol::{Request, ServerEvent, decode_request, encode_event};
use crate::provider::Provider;
use crate::transport::Stream;
use anyhow::Result;
use jcode_agent_runtime::InterruptSignal;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{RwLock, broadcast};

type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;

#[expect(
    clippy::too_many_arguments,
    reason = "debug client wiring fans out across sessions, swarms, files, channels, jobs, and transport state"
)]
pub(in crate::server) async fn handle_debug_client(
    stream: Stream,
    sessions: crate::server::SessionAgents,
    is_processing: Arc<RwLock<bool>>,
    session_id: Arc<RwLock<String>>,
    provider: Arc<dyn Provider>,
    client_connections: Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    shared_context: Arc<RwLock<HashMap<String, HashMap<String, SharedContext>>>>,
    swarm_plans: Arc<RwLock<HashMap<String, VersionedPlan>>>,
    swarm_coordinators: Arc<RwLock<HashMap<String, String>>>,
    file_touch: FileTouchService,
    channel_subscriptions: ChannelSubscriptions,
    channel_subscriptions_by_session: ChannelSubscriptions,
    client_debug_state: Arc<RwLock<ClientDebugState>>,
    client_debug_response_tx: broadcast::Sender<(u64, String)>,
    debug_jobs: Arc<RwLock<HashMap<String, DebugJob>>>,
    event_history: Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: broadcast::Sender<SwarmEvent>,
    server_identity: ServerIdentity,
    server_start_time: std::time::Instant,
    ambient_runner: Option<AmbientRunnerHandle>,
    mcp_pool: Option<Arc<crate::mcp::SharedMcpPool>>,
    shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    soft_interrupt_queues: super::super::SessionInterruptQueues,
) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break;
        }

        let request = match decode_request(&line) {
            Ok(r) => r,
            Err(e) => {
                let event = ServerEvent::Error {
                    id: 0,
                    message: format!("Invalid request: {}", e),
                    retry_after_secs: None,
                    server_resumes: false,
                };
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
                continue;
            }
        };

        // Transfer control acquires the exclusive idle gate itself. Keeping a
        // shared request reservation here would make it reject its own request.
        let transfer_control = matches!(&request, Request::DebugCommand { command, .. }
            if command.trim().starts_with("group_transfer:") || command.trim().starts_with("server:group_transfer:"));
        // An event subscription is a passive stream that stays open for the
        // life of the observer (status bars, dashboards). Reserving activity
        // for it would block every group transfer until the observer exits.
        let read_only_probe = matches!(&request, Request::Ping { .. })
            || matches!(&request, Request::DebugCommand { command, .. }
                if is_event_subscription_command(command));
        let _request_activity = match if transfer_control || read_only_probe {
            Ok(None)
        } else {
            // Debug commands that name a session only affect that session.
            match &request {
                Request::DebugCommand {
                    session_id: Some(session),
                    ..
                } if !session.trim().is_empty() => crate::runtime_activity::global()
                    .try_enter_session(session)
                    .map(Some),
                _ => crate::runtime_activity::global().try_enter().map(Some),
            }
        } {
            Ok(activity) => activity,
            Err(error) => {
                writer
                    .write_all(
                        encode_event(&ServerEvent::Error {
                            server_resumes: false,
                            id: request.id(),
                            message: error.to_string(),
                            retry_after_secs: None,
                        })
                        .as_bytes(),
                    )
                    .await?;
                continue;
            }
        };
        match request {
            Request::Ping { id } => {
                let event = super::super::session_connections::connection_presence_pong(
                    id,
                    &client_connections,
                    &swarm_members,
                )
                .await;
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
            }

            Request::GetState { id } => {
                let current_session_id = session_id.read().await.clone();
                let sessions = sessions.read().await;
                let message_count = sessions.len();

                let event = ServerEvent::State {
                    id,
                    session_id: current_session_id,
                    message_count,
                    is_processing: *is_processing.read().await,
                    pending_soft_interrupts: None,
                };
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
            }

            Request::Transcript {
                id,
                text,
                mode,
                session_id: requested_session,
            } => {
                let event = match inject_transcript(
                    id,
                    text,
                    mode,
                    requested_session,
                    &client_connections,
                    &client_debug_state,
                    &swarm_members,
                )
                .await
                {
                    Ok(event) => event,
                    Err(err) => ServerEvent::Error {
                        id,
                        message: err.to_string(),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                };
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
            }

            Request::VoiceActivity {
                id,
                session_id,
                activity,
            } => {
                let event = forward_voice_activity(id, &session_id, activity, &swarm_members).await;
                writer.write_all(encode_event(&event).as_bytes()).await?;
            }

            Request::DebugCommand {
                id,
                command,
                session_id: requested_session,
            } => {
                if !debug_command_authorized(&command, debug_control_allowed()) {
                    let event = ServerEvent::Error {
                        id,
                        message: "Debug control is disabled. Set JCODE_DEBUG_CONTROL=1, enable display.debug_socket, or start the shared server from a self-dev session.".to_string(),
                        retry_after_secs: None,
                        server_resumes: false,
                    };
                    let json = encode_event(&event);
                    writer.write_all(json.as_bytes()).await?;
                    continue;
                }

                // Parse namespaced command
                let (namespace, cmd) = parse_namespaced_command(&command);

                let result = match namespace {
                    "client" => {
                        client_forward::forward(
                            requested_session.as_deref(),
                            cmd,
                            &client_connections,
                            &client_debug_state,
                            &client_debug_response_tx,
                        )
                        .await
                    }
                    "tester" => {
                        // Handle tester commands
                        execute_tester_command(cmd).await
                    }
                    _ => {
                        // Server commands (default)
                        match super::super::group_transfer::handle(
                            cmd,
                            &sessions,
                            &super::super::SwarmState {
                                members: Arc::clone(&swarm_members),
                                swarms_by_id: Arc::clone(&swarms_by_id),
                                plans: Arc::clone(&swarm_plans),
                                coordinators: Arc::clone(&swarm_coordinators),
                            },
                        )
                        .await
                        {
                            Err(error) => Err(error),
                            Ok(Some(output)) => Ok(output),
                            Ok(None) => {
                                if let Some(output) =
                                    maybe_handle_job_command(cmd, &debug_jobs).await?
                                {
                                    Ok(output)
                                } else if let Some(output) = maybe_handle_session_admin_command(
                                    cmd,
                                    &sessions,
                                    &session_id,
                                    &provider,
                                    &swarm_members,
                                    &swarms_by_id,
                                    &swarm_coordinators,
                                    &swarm_plans,
                                    &event_history,
                                    &event_counter,
                                    &swarm_event_tx,
                                    &soft_interrupt_queues,
                                    mcp_pool.clone(),
                                )
                                .await?
                                {
                                    Ok(output)
                                } else if let Some(output) = maybe_handle_server_state_command(
                                    cmd,
                                    &sessions,
                                    &client_connections,
                                    &swarm_members,
                                    &client_debug_state,
                                    &server_identity,
                                    server_start_time,
                                    &swarms_by_id,
                                    &shared_context,
                                    &swarm_plans,
                                    &swarm_coordinators,
                                    &file_touch,
                                    &channel_subscriptions,
                                    &channel_subscriptions_by_session,
                                    &debug_jobs,
                                    &event_history,
                                    &shutdown_signals,
                                    &soft_interrupt_queues,
                                )
                                .await?
                                {
                                    Ok(output)
                                } else if let Some(output) = maybe_handle_swarm_read_command(
                                    cmd,
                                    &sessions,
                                    &swarm_members,
                                    &swarms_by_id,
                                    &shared_context,
                                    &swarm_plans,
                                    &swarm_coordinators,
                                    &file_touch,
                                    &channel_subscriptions,
                                    &server_identity,
                                )
                                .await?
                                {
                                    Ok(output)
                                } else if let Some(output) = maybe_handle_swarm_write_command(
                                    cmd,
                                    &DebugSwarmWriteContext {
                                        session_id: &session_id,
                                        swarm_members: &swarm_members,
                                        swarms_by_id: &swarms_by_id,
                                        shared_context: &shared_context,
                                        swarm_plans: &swarm_plans,
                                        swarm_coordinators: &swarm_coordinators,
                                    },
                                )
                                .await?
                                {
                                    Ok(output)
                                } else if let Some(output) =
                                    maybe_handle_ambient_command(cmd, &ambient_runner, &provider)
                                        .await?
                                {
                                    Ok(output)
                                } else if maybe_handle_event_subscription_command(
                                    id,
                                    cmd,
                                    &swarm_event_tx,
                                    &mut writer,
                                )
                                .await?
                                {
                                    return Ok(());
                                } else if let Some(output) =
                                    maybe_handle_event_query_command(cmd, &event_history).await
                                {
                                    Ok(output)
                                } else if cmd == "swarm:help" {
                                    Ok(swarm_debug_help_text())
                                } else if cmd == "help" {
                                    Ok(debug_help_text())
                                } else if let Some(choice) = cmd.strip_prefix("set_model_choice:") {
                                    model_choice::handle(
                                        choice,
                                        requested_session.as_deref(),
                                        &sessions,
                                        &client_connections,
                                        &swarm_members,
                                    )
                                    .await
                                } else {
                                    match resolve_debug_session(
                                        &sessions,
                                        &session_id,
                                        requested_session,
                                    )
                                    .await
                                    {
                                        Ok((_session, agent)) => {
                                            execute_debug_command(
                                                agent,
                                                cmd,
                                                Arc::clone(&debug_jobs),
                                                Some(&server_identity),
                                                Some(DebugInterruptContext {
                                                    session_id: _session,
                                                    shutdown_signals: Arc::clone(&shutdown_signals),
                                                    soft_interrupt_queues: Arc::clone(
                                                        &soft_interrupt_queues,
                                                    ),
                                                }),
                                            )
                                            .await
                                        }
                                        Err(e) => Err(e),
                                    }
                                }
                            }
                        }
                    }
                };

                let (ok, output) = match result {
                    Ok(output) => (true, output),
                    Err(e) => (false, e.to_string()),
                };
                let event = ServerEvent::DebugResponse { id, ok, output };
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
            }

            _ => {
                // Debug socket only allows ping, state, and debug_command
                let event = ServerEvent::Error {
                    id: request.id(),
                    message: "Debug socket only allows ping, state, and debug_command".to_string(),
                    retry_after_secs: None,
                    server_resumes: false,
                };
                let json = encode_event(&event);
                writer.write_all(json.as_bytes()).await?;
            }
        }
    }

    Ok(())
}
