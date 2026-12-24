//! Purpose: Own one client connection's attachment, request dispatch, stream forwarding and disconnect lifecycle.
//! Invariants: Connection and canonical session registries own attachments; metadata commands verify OS peer identity and execute through a bounded adapter; legacy request semantics remain compatible.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/agent.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/account_startup.rs
//! ├── crates/jcode-app-core/src/server/client_account_retry.rs
//! ├── crates/jcode-app-core/src/server/client_actions.rs
//! ├── crates/jcode-app-core/src/server/client_checkpoint.rs
//! ├── crates/jcode-app-core/src/server/client_comm.rs
//! ├── crates/jcode-app-core/src/server/client_comm_swarms.rs
//! ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_catalog_retry_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_dispatch.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_logging.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_metadata_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_request_line_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
//! ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
//! ├── crates/jcode-app-core/src/server/client_processing.rs
//! ├── crates/jcode-app-core/src/server/client_runtime_types.rs
//! ├── crates/jcode-app-core/src/server/client_session.rs
//! ├── crates/jcode-app-core/src/server/client_state.rs
//! ├── crates/jcode-app-core/src/server/client_subscribe_context.rs
//! ├── crates/jcode-app-core/src/server/client_target_attach_tests.rs
//! ├── crates/jcode-app-core/src/server/client_turn_execution.rs
//! ├── crates/jcode-app-core/src/server/client_writer.rs
//! ├── crates/jcode-app-core/src/server/comm_await.rs
//! ├── crates/jcode-app-core/src/server/comm_control.rs
//! ├── crates/jcode-app-core/src/server/comm_plan.rs
//! ├── crates/jcode-app-core/src/server/comm_session.rs
//! ├── crates/jcode-app-core/src/server/comm_sync.rs
//! ├── crates/jcode-app-core/src/server/connection_metadata.rs
//! ├── crates/jcode-app-core/src/server/model_catalog_retry.rs
//! ├── crates/jcode-app-core/src/server/provider_control.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-app-core/src/server/session_accounts_tests.rs
//! ├── crates/jcode-app-core/src/server/session_metadata.rs
//! ├── crates/jcode-app-core/src/server/transport_events.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-base/src/bus.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/id.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/runtime_activity.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── crates/jcode-protocol/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: futures [runtime]
//! ├── external: jcode_agent_runtime [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/client_event_control.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_admission.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_cancel_resume_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_catalog_retry_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_disconnect.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_dispatch.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_events.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_03_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_request_line_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/control_requests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/soft_interrupt_dispatch.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! └── crates/jcode-app-core/src/server/session_metadata.rs
use super::client_actions::{
    AskUserResponses, NotifySessionContext, handle_ask_user_response, handle_compact,
    handle_input_shell, handle_notify_session, handle_rename_session, handle_run_subagent,
    handle_set_feature, handle_set_session_saved, handle_set_subagent_model, handle_split,
    handle_stdin_response, handle_transfer, handle_trigger_memory_extraction,
};
use super::client_comm::{
    handle_comm_channel_members, handle_comm_list, handle_comm_list_channels, handle_comm_message,
    handle_comm_read, handle_comm_share, handle_comm_subscribe_channel,
    handle_comm_unsubscribe_channel,
};
use super::client_comm_swarms::{handle_comm_list_swarms, handle_comm_set_swarm_label};
use super::client_disconnect_cleanup::{cleanup_client_connection, detach_client_attachment};
use super::client_lifecycle_logging::{
    ServerRequestLifecycleFields, interrupt_request_log_fields, request_payload_summary,
    request_type_from_line, request_type_is_read_only, server_request_lifecycle_fields,
};
use super::client_lightweight_control::{
    LightweightControlContext, handle_lightweight_control_request, parse_swarm_spawn_mode,
};
use super::client_session::response_capability::{
    disconnect as disconnect_response, refresh_session,
};
use super::client_session::{
    handle_clear_session, handle_reload, handle_resume_session, handle_subscribe,
};
use super::client_state::{
    handle_get_compacted_history, handle_get_history, handle_get_model_catalog, handle_get_state,
};
use super::client_writer::write_direct_event;
use super::comm_await::{CommAwaitMembersContext, handle_comm_await_members};
use super::comm_control::{
    handle_client_debug_command, handle_client_debug_response, handle_comm_assign_next,
    handle_comm_assign_role, handle_comm_assign_task, handle_comm_task_control,
};
use super::comm_plan::{
    handle_comm_approve_plan, handle_comm_propose_plan, handle_comm_reject_plan,
};
use super::comm_session::{handle_comm_spawn, handle_comm_stop};
use super::comm_sync::{
    CommResyncPlanContext, handle_comm_plan_status, handle_comm_read_context,
    handle_comm_resync_plan, handle_comm_status, handle_comm_summary,
};
use super::provider_control::{
    apply_subscribe_account_pins, handle_replace_session_account_identity,
    handle_set_account_failover, handle_set_default_account, handle_set_session_account_request,
};
use super::provider_control::{
    handle_cycle_model, handle_invalidate_anthropic_usage, handle_invalidate_openai_usage,
    handle_notify_auth_changed, handle_refresh_models, handle_set_compaction_mode,
    handle_set_context_cap, handle_set_model, handle_set_premium_mode, handle_set_reasoning_effort,
    handle_set_route, handle_set_service_tier, handle_set_transport,
    handle_switch_anthropic_account, handle_switch_openai_account,
    try_available_models_catalog_offloaded,
};
use super::{
    AwaitMembersRuntime, ClientConnectionInfo, ClientDebugState, FileTouchService,
    SessionControlHandle, SessionInterruptQueues, SharedContext, SwarmEvent, SwarmMember,
    SwarmMutationRuntime, VersionedPlan, format_structured_completion_report,
    register_session_interrupt_queue, send_swarm_plan_to_session, truncate_detail,
    update_member_status, update_member_status_with_report, update_member_status_with_report_tldr,
};
use crate::agent::Agent;
use crate::bus::{Bus, BusEvent};
use crate::hooks::with_client_terminal_env;
use crate::id;
use crate::protocol::{
    self, Request, ServerEvent, decode_request, encode_event, encode_event_into,
};
use crate::provider::Provider;
use crate::tool::{self, Registry};
use crate::transport::Stream;
use anyhow::Result;
use futures::FutureExt;
use jcode_agent_runtime::{InterruptSignal, SoftInterruptSource};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

use super::SessionAgents;
use super::reload_recovery::{recovery_turns, shutdown};
#[path = "session_metadata.rs"]
pub(super) mod session_metadata;
type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;
const RELOAD_STARTING_GUARD_MAX_AGE: Duration = Duration::from_secs(30);
const REQUEST_HANDLER_STALL_THRESHOLDS_MS: [u64; 3] = [2_000, 10_000, 60_000];
#[path = "client_checkpoint.rs"]
mod checkpoint;

#[path = "client_subscribe_context.rs"]
mod subscribe_context;
use subscribe_context::*;

#[path = "transport_events.rs"]
mod transport_events;
use transport_events::event_for_transport;

#[path = "client_runtime_types.rs"]
mod runtime_types;
use runtime_types::*;

#[path = "client_account_retry.rs"]
mod account_retry;

#[path = "request_watchdog.rs"]
mod request_watchdog;
use request_watchdog::{
    RequestHandlerWatchdog, RequestHandlerWatchdogContext, log_request_lifecycle_handled,
    reject_if_agent_busy_for_request, send_agent_busy_error, should_start_idle_soft_interrupt,
};
#[path = "client_event_control.rs"]
mod client_event_control;
use client_event_control::*;

#[path = "model_catalog_retry.rs"]
mod model_catalog_retry;
use model_catalog_retry::ModelCatalogRetry;

#[cfg(test)]
#[path = "client_lifecycle_catalog_retry_tests.rs"]
mod model_catalog_retry_tests;

#[path = "client_processing.rs"]
mod client_processing;
#[cfg(test)]
pub(super) use client_processing::complete_client_turn;
use client_processing::{
    append_context_message, cancel_processing_message, cancel_soft_interrupts_by_id,
    clear_soft_interrupts, move_tool_to_background, queue_soft_interrupt,
    queue_wake_for_parked_turn, reconcile_processing_completions, record_processing_completion,
    send_pending_account_notices, spawn_queue_drain, start_processing_message,
    start_processing_message_with_lease, try_available_models_snapshot,
};

#[path = "client_turn_execution.rs"]
mod turn_execution;
#[cfg(test)]
pub(super) use turn_execution::process_message_streaming_mpsc;
use turn_execution::read_request_line;
pub(super) use turn_execution::{
    process_reserved_message_streaming_mpsc, process_reserved_message_with_role,
};

#[cfg(test)]
#[path = "client_lifecycle_tests.rs"]
mod tests;

#[path = "connection_metadata.rs"]
mod connection_metadata;
use connection_metadata::*;

#[cfg(test)]
#[path = "client_lifecycle_metadata_tests.rs"]
mod metadata_tests;

#[cfg(test)]
#[path = "client_lifecycle_cancel_resume_tests.rs"]
mod cancel_resume_tests;

#[cfg(test)]
#[path = "client_target_attach_tests.rs"]
mod target_attach_tests;

#[cfg(test)]
#[path = "session_accounts_tests.rs"]
mod session_accounts_tests;

#[cfg(test)]
#[path = "client_lifecycle_request_line_tests.rs"]
mod request_line_tests;

pub(super) use startup::handle_client;
use std::ops::ControlFlow;

#[path = "client_lifecycle_admission.rs"]
mod admission;
#[path = "client_lifecycle_controls.rs"]
mod controls;
#[path = "client_lifecycle_disconnect.rs"]
mod disconnect;
#[path = "client_lifecycle_dispatch.rs"]
mod dispatch;
#[path = "client_lifecycle_events.rs"]
mod events;
#[path = "client_lifecycle_provider.rs"]
mod provider;
#[path = "client_lifecycle_runtime.rs"]
mod runtime;
#[path = "client_lifecycle_session.rs"]
mod session;
#[path = "client_lifecycle_startup.rs"]
mod startup;
#[path = "client_lifecycle_state.rs"]
mod state;
#[path = "client_lifecycle_subscribe.rs"]
mod subscribe;
#[path = "client_lifecycle_swarm.rs"]
mod swarm;
#[path = "client_lifecycle_swarm_work.rs"]
mod swarm_work;
#[path = "client_lifecycle_turns.rs"]
mod turns;

enum Dispatch {
    Handled,
    // The request replied early and must skip attachment updates.
    Next,
    Disconnect,
}

struct Connection<'a> {
    control: LightweightControlContext<'a>,
    client_count: Arc<RwLock<usize>>,
    client_debug_state: Arc<RwLock<ClientDebugState>>,
    client_debug_response_tx: broadcast::Sender<(u64, String)>,
    server_name: String,
    server_icon: String,
    shutdown_signals: Arc<RwLock<HashMap<String, InterruptSignal>>>,
    metadata_peer: session_metadata::MetadataPeer,
    reader: BufReader<crate::transport::ReadHalf>,
    writer: Arc<Mutex<crate::transport::WriteHalf>>,
    client_connection_id: String,
    client_debug_id: String,
    startup_accounts: Option<crate::server::account_startup::Prepared>,
    cli_accounts: Option<crate::server::account_startup::Prepared>,
    initialization_activity: Option<crate::runtime_activity::ActivityReservation>,
    agent: Arc<Mutex<Agent>>,
    provider: Arc<dyn Provider>,
    registry: Registry,
    session_control: SessionControlHandle,
    client_session_id: String,
    friendly_name: Option<String>,
    current_client_instance_id: Option<String>,
    // App name from the API Hello, used to enable mobile push per session.
    connection_client_name: Option<String>,
    active_terminal_env: Vec<(String, String)>,
    client_subscribed: bool,
    provisional_session: bool,
    client_selfdev: bool,
    swarm_enabled: bool,
    continue_on_disconnect: bool,
    supports_turn_identity: bool,
    supports_pdf_panels: bool,
    supports_session_accounts: Arc<AtomicBool>,
    supports_server_failover: bool,
    // Reuses input already saved before an automatic account switch.
    account_retry: account_retry::AccountRetry,
    // The initial Subscribe attaches only to a live session.
    live_only: bool,
    supports_ask_user: Arc<AtomicBool>,
    // Keep only the window preference, never a session-specific prefix fingerprint.
    recent_history_messages: Option<usize>,
    client_is_processing: bool,
    processing_message_id: Option<u64>,
    processing_session_id: Option<String>,
    processing_task: Option<tokio::task::JoinHandle<()>>,
    processing_done_tx: mpsc::UnboundedSender<ProcessingCompletion>,
    processing_done_rx: mpsc::UnboundedReceiver<ProcessingCompletion>,
    mcp_control_slots: Arc<tokio::sync::Semaphore>,
    client_event_tx: mpsc::UnboundedSender<ServerEvent>,
    disconnect_rx: mpsc::UnboundedReceiver<()>,
    debug_cmd_rx: mpsc::UnboundedReceiver<(u64, String)>,
    bus_rx: broadcast::Receiver<BusEvent>,
    last_available_models_snapshot: Option<Arc<str>>,
    model_catalog_retry: ModelCatalogRetry,
    model_usage_updates_enabled: bool,
    last_pushed_todos: Option<(String, String)>,
    stdin_req_tx: mpsc::UnboundedSender<crate::tool::ClientInputRequest>,
    stdin_responses: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<String>>>>,
    ask_user_responses: AskUserResponses,
    tool_approvals: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<Option<bool>>>>>,
    tool_approval_session: Option<String>,
    // Held from Subscribe to the client's first `SetToolApproval`.
    tool_approval_setup: Option<Arc<()>>,
    event_handle: tokio::task::JoinHandle<()>,
    stdin_forwarder: tokio::task::JoinHandle<()>,
}

impl Connection<'_> {
    fn send_event(&self, event: ServerEvent) {
        if let Err(error) = self.client_event_tx.send(event) {
            crate::logging::debug(&format!(
                "Client disconnected before event delivery: {error}"
            ));
        }
    }
}

impl<'a> LightweightControlContext<'a> {
    fn swarm_status(&self) -> SwarmStatusRefs<'a> {
        SwarmStatusRefs {
            members: self.swarm_members,
            swarms_by_id: self.swarms_by_id,
            event_history: self.event_history,
            event_counter: self.event_counter,
            event_tx: self.swarm_event_tx,
        }
    }
}
