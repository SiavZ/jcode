// Purpose: Assemble daemon services, shared session types and socket controls.
// Invariants: Preserve the server API and run blocking work inline on a current-thread runtime.
// Outbound module/file tree:
// crates/jcode-app-core/src/server.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/ambient_runner.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/available_models_dedup.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_api.rs
// ├── crates/jcode-app-core/src/server/client_comm.rs
// ├── crates/jcode-app-core/src/server/client_comm_channels.rs
// ├── crates/jcode-app-core/src/server/client_comm_context.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_comm_swarms.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_logging.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/closed_session.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_sync.rs
// ├── crates/jcode-app-core/src/server/configured_name.rs
// ├── crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug_ambient.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec.rs
// ├── crates/jcode-app-core/src/server/debug_events.rs
// ├── crates/jcode-app-core/src/server/debug_help.rs
// ├── crates/jcode-app-core/src/server/debug_jobs.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_session_admin.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write.rs
// ├── crates/jcode-app-core/src/server/debug_testers.rs
// ├── crates/jcode-app-core/src/server/durable_state.rs
// ├── crates/jcode-app-core/src/server/file_activity.rs
// ├── crates/jcode-app-core/src/server/file_activity_tests.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/group_transfer.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/idle_hibernation.rs
// ├── crates/jcode-app-core/src/server/idle_monitor_tests.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/live_status.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/memory_monitor.rs
// ├── crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/power_activity.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/queue_tests.rs
// ├── crates/jcode-app-core/src/server/recovered_assignment.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_marker_scope_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/server/runtime_mcp.rs
// ├── crates/jcode-app-core/src/server/runtime_memory_sampling.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_host.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_sessions.rs
// ├── crates/jcode-app-core/src/server/runtime_support.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/session_connections.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/socket_tests.rs
// ├── crates/jcode-app-core/src/server/startup_tests.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/subscribe_working_dir.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/swarm_labels.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/swarm_watchdog.rs
// ├── crates/jcode-app-core/src/server/t3_thread_post.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/server/worker_reaper.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server.rs
// ├── ./crates/jcode-app-core/src/agent/provider/{selection.rs}
// ├── ./crates/jcode-app-core/src/agent/{serverless_route_safety_tests.rs, session_restore.rs, turn_streaming_mpsc_helpers.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_execution/{entry.rs} ./crates/jcode-app-core/src/agent/turn_loops/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_ownership/{swarm_nudge.rs}
// ├── ./crates/jcode-app-core/src/agent/turn_streaming_mpsc/{driver.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/{usage_history.rs}
// ├── ./crates/jcode-app-core/src/ambient/{runner_delivery.rs, runner_live_delivery_tests.rs}
// ├── ./crates/jcode-app-core/src/{lib.rs, server_spawn.rs, session_launch.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup.rs, account_startup_socket_tests.rs, bus_monitor.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle.rs, client_lifecycle_daemon_continuation_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_02_tests.rs, client_lifecycle_part_03_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_04_tests.rs, client_lifecycle_part_05_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_runtime.rs, client_lifecycle_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_socket_tests.rs, client_lifecycle_startup.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_state.rs, client_lifecycle_swarm_work.rs}
// ├── ./crates/jcode-app-core/src/server/{client_lifecycle_tests.rs, client_lifecycle_wake_tests.rs, client_session.rs}
// ├── ./crates/jcode-app-core/src/server/{client_settings.rs, client_state.rs, comm_control.rs, comm_control_assigned.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_plan.rs, comm_plan_tests.rs, comm_report_durability_tests.rs, comm_session.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_session_agent_def_tests.rs, comm_session_stop.rs, comm_spawn_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_sync.rs, comm_sync_summary_tests.rs, debug_command_exec.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_model_choice.rs, debug_server_state.rs, debug_session_admin.rs}
// ├── ./crates/jcode-app-core/src/server/{debug_swarm_read.rs, debug_swarm_write.rs, debug_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_durable_recovery_tests.rs, headless_live_turn_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{headless_recovery.rs, headless_recovery_tests.rs, idle_monitor_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{instance.rs, lane_dispatch.rs, lifecycle.rs, lightweight_member.rs, live_turn.rs}
// ├── ./crates/jcode-app-core/src/server/{maintenance.rs, power_activity.rs, provider_control.rs, recovered_assignment.rs}
// ├── ./crates/jcode-app-core/src/server/{reload_recovery_shutdown.rs, runtime.rs, session_lifecycle.rs, session_manager.rs}
// ├── ./crates/jcode-app-core/src/server/{startup_recovery_tests.rs, startup_tests.rs, tests.rs, usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{worker_reaper.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{continuations.rs, reattach.rs, sdk_callbacks.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{shutdown_recovery.rs, shutdown_recovery_replays.rs}
// ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{socket_turns.rs, system_prompt.rs}
// ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, restore.rs, resume.rs, subscribe.rs}
// ├── ./crates/jcode-app-core/src/server/client_session_tests/{concurrency.rs}
// ├── ./crates/jcode-app-core/src/server/client_state/{history.rs, live_history.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{assign.rs, dispatch.rs, handoff.rs, plan_changes.rs, task_control.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control/{wake.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{assign_double.rs}
// ├── ./crates/jcode-app-core/src/server/comm_plan/{proposal.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{coordination.rs, spawn.rs}
// ├── ./crates/jcode-app-core/src/server/comm_sync/{plan.rs} ./crates/jcode-app-core/src/server/debug/{clients.rs}
// ├── ./crates/jcode-app-core/src/server/debug/{connection.rs}
// ├── ./crates/jcode-app-core/src/server/debug_command_exec/{diagnostics.rs, tests.rs}
// ├── ./crates/jcode-app-core/src/server/debug_tests/{transcript_routing_tests.rs}
// ├── ./crates/jcode-app-core/src/server/group_transfer_tests/{admission.rs}
// ├── ./crates/jcode-app-core/src/server/headless_durable_recovery_tests/{resume_and_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/headless_recovery_tests/{daemon_stop.rs, reconnect.rs}
// ├── ./crates/jcode-app-core/src/server/lifecycle/{shutdown.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/{deferred_operations.rs}
// ├── ./crates/jcode-app-core/src/server/swarm/{departure.rs, progress.rs, restart_notice.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_persistence_tests/{backups.rs, migration.rs}
// ├── ./crates/jcode-app-core/src/server/usage_limit_resume/{driver.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{cancellation.rs, handoff_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{swarm.rs, swarm_part_01.rs}
// ├── ./crates/jcode-app-core/src/tool/{communicate_tests.rs, registry_mcp.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{assign_next.rs, assignment.rs, background_wait.rs, end_to_end.rs}
// ├── ./crates/jcode-app-core/src/tool/communicate_tests/{messaging.rs}
// ├── ./crates/jcode-app-core/src/tool/remote_exec/{tests.rs} ./crates/jcode-app-core/src/tool/remote_exec/worker/{local.rs}
// ├── ./crates/jcode-app-core/src/tool/selfdev/{launch.rs, mod.rs, reload.rs, reload_manifest_tests.rs, setup.rs, status.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_desktop.rs, remote_header_hint.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{remote_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{connect.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{errors.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{session_persistence.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/{reload_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{ssh_remote.rs} ./crates/jcode-tui/src/tui/backend/{startup_connection.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_tests.rs} ./src/cli/acp/{jcode_ext.rs} ./src/cli/acp/tests/{session_attach.rs}
// ├── ./src/cli/cloud_move/{credentials.rs} ./src/cli/commands/{live_session.rs, server_control.rs, todo_followup.rs}
// ├── ./src/cli/{dispatch.rs, startup.rs, tui_launch.rs} ./src/cli/dispatch/{default_launch.rs, server_commands.rs}
// ├── ./src/cli/dispatch/{server_lifecycle.rs, serverless_launch.rs} ./src/cli/dispatch/server_lifecycle/{spawn.rs}
// └── ./src/cli/dispatch/tests/{server_lifecycle.rs} ./src/cli/login/{after_login.rs}
mod account_startup;
mod account_usage;
mod available_models_cache;
mod available_models_dedup;
mod await_members_state;
pub use await_members_state::set_dependency_delivery as set_await_dependency_delivery;
pub(crate) use await_members_state::subscribe_dependency as subscribe_await_dependency;
mod background_tasks;
mod client_actions;
pub use self::client_actions::fork_session;
pub use self::comm_session::apply_feedback_model_override;
pub use self::usage_limit_resume::{cancel_pending_resume, stop_pending_resume};
mod client_api;
mod client_comm;
mod client_comm_channels;
mod client_comm_context;
mod client_comm_message;
mod client_comm_swarms;
mod client_disconnect_cleanup;
mod client_lifecycle;
mod client_lifecycle_logging;
mod client_lightweight_control;
mod client_session;
mod client_state;
mod model_refresh;
mod session_connections;
pub(crate) use client_state::provider_oauth_email;
mod client_writer;
mod comm_await;
mod comm_control;
mod comm_plan;
mod comm_session;
mod comm_sync;
mod configured_name;
mod credential_watch;
use configured_name::normalize_configured_server_name;
mod debug;
mod debug_ambient;
mod debug_command_exec;
mod debug_events;
mod debug_help;
mod debug_jobs;
mod debug_server_state;
mod debug_session_admin;
mod debug_swarm_read;
mod debug_swarm_write;
mod debug_testers;
mod durable_state;
mod group_transfer;
mod headless;
pub use group_transfer::{GroupTransferBundle, GroupTransferSelection, GroupTransferSession};
pub use swarm_persistence::{PersistedSwarmMember, PersistedSwarmState, PersistedVersionedPlan};
mod idle_hibernation;
mod jade_relay;
pub(crate) mod lane_dispatch;
mod lifecycle;
mod live_status;
pub(crate) use live_status::CaptureStatus;
mod live_turn;
mod mobile_local;
mod provider_control;
mod reload;
mod reload_recovery;
pub(crate) use reload_recovery::recovery_turns::input_saved as recovery_input_saved;
mod closed_session;
pub use closed_session::end_closed_session;
mod reload_state;
mod reload_trace;
mod runtime;
mod runtime_commands;
mod runtime_mcp;
mod runtime_special_commands;
mod runtime_ssh_accounts;
mod runtime_ssh_host;
mod runtime_ssh_loops;
mod runtime_ssh_sessions;
mod runtime_upgrade;
pub(crate) mod socket;
mod swarm;
mod swarm_agent_defs;
mod swarm_agent_policy;
mod swarm_channels;
mod swarm_labels;
mod swarm_mutation_state;
mod swarm_persistence;
pub(crate) mod swarm_todo_link;
mod swarm_watchdog;
mod t3_thread_post;
mod turn_failover;
mod usage_limit_resume;
mod util;
mod worker_reaper;
mod worker_revive;
pub(super) use self::await_members_state::AwaitMembersRuntime;
use self::background_tasks::{
    dispatch_background_task_completion, dispatch_background_task_progress,
    dispatch_background_task_stalled, dispatch_swarm_await_completion,
    dispatch_swarm_batch_progress, dispatch_swarm_output_tail, dispatch_swarm_runtime_status,
    dispatch_swarm_todo_progress, dispatch_swarm_tool_activity, dispatch_ui_activity,
};
use self::debug::{ClientConnectionInfo, ClientDebugState};
use self::debug_jobs::DebugJob;
use self::headless::create_headless_session;
pub(crate) use self::headless::restore_fork_route;
use self::reload::await_reload_signal;
use self::runtime::ServerRuntime;
use self::swarm::{
    MAX_SWARM_MEMBERS, broadcast_swarm_plan, broadcast_swarm_plan_with_previous,
    broadcast_swarm_status, expired_terminal_member_ids, member_consumes_swarm_capacity,
    record_swarm_event, record_swarm_event_for_session, refresh_swarm_task_staleness,
    remove_plan_participant, remove_session_from_swarm, rename_plan_participant, run_swarm_message,
    send_swarm_plan_to_session, set_member_task_label, swarm_is_self_or_ancestor, truncate_detail,
    update_member_status, update_member_status_with_report, update_member_status_with_report_tldr,
};
use self::swarm_channels::{
    remove_session_channel_subscriptions, subscribe_session_to_channel,
    unsubscribe_session_from_channel,
};
pub(super) use self::swarm_mutation_state::SwarmMutationRuntime;
pub(crate) use self::swarm_persistence::standalone_active_workers;
use self::swarm_persistence::{
    LoadedSwarmRuntimeState, load_runtime_state as load_persisted_swarm_runtime_state,
    persist_swarm_state as persist_swarm_state_snapshot, swarm_operation_lock,
};
#[cfg(test)]
use self::swarm_persistence::{capture_swarm_state_version, remove_swarm_state_if_version};
use self::util::get_shared_mcp_pool;
use crate::agent::Agent;
use crate::ambient_runner::AmbientRunnerHandle;
use crate::bus::{Bus, BusEvent};
use crate::protocol::{NotificationType, ServerEvent};
use crate::provider::Provider;
use crate::runtime_memory_log::{
    RuntimeMemoryLogController, RuntimeMemoryLogSampling, RuntimeMemoryLogTrigger,
    ServerRuntimeMemoryBackground, ServerRuntimeMemoryClients, ServerRuntimeMemoryEmbeddings,
    ServerRuntimeMemorySample, ServerRuntimeMemoryServer, ServerRuntimeMemorySessions,
    ServerRuntimeMemoryTopSession,
};
use crate::transport::Listener;
use anyhow::Result;
use jcode_agent_runtime::InterruptSignal;
use jcode_swarm_core::{format_structured_completion_report, summarize_plan_items};
use session_lifecycle::ReloadContext;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OnceCell, RwLock, broadcast, mpsc};
use worker_reaper::reap_idle_spawned_workers;

mod session_manager;
pub(crate) use session_manager::another_daemon_owns_session;
pub(super) use session_manager::{SessionManager, remove_session_entry};
pub(super) type SessionAgents = Arc<SessionManager>;
pub(super) type ChannelSubscriptions =
    Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;

mod bus_monitor;
mod daemon;
mod initialization;
mod maintenance;
mod memory_monitor;
mod session_lifecycle;
#[cfg(test)]
pub(super) use session_lifecycle::remove_persisted_swarm_state_for;
use session_lifecycle::{
    has_live_headless_worker, headless_member_should_restore, headless_reload_continuation_message,
    idle_monitor_should_start, prune_expired_terminal_swarm_members,
};
pub(super) use session_lifecycle::{persist_swarm_state_for, set_live_session_env};

#[path = "server/server_name_config.rs"]
mod server_name_config;

#[path = "server/runtime_memory_sampling.rs"]
mod runtime_memory_sampling;
use runtime_memory_sampling::{
    capture_runtime_memory_attribution_sample, capture_runtime_memory_process_sample,
};

mod state;
mod subscribe_working_dir;

pub(crate) use self::state::background_tool_signal_for_session;
use self::state::latest_peer_touches;
#[cfg(test)]
pub(crate) use self::state::register_background_tool_signal as register_background_tool_signal_for_tests;
pub use self::state::{
    FileAccess, SessionControlHandle, SharedContext, SwarmEvent, SwarmEventType, SwarmMember,
    SwarmState,
};
use self::state::{
    SessionInterruptQueues, fanout_live_client_event, fanout_session_event,
    queue_soft_interrupt_for_session, register_background_tool_signal,
    register_session_event_sender, register_session_interrupt_queue, remove_background_tool_signal,
    remove_session_interrupt_queue, rename_background_tool_signal, unregister_session_event_sender,
};
pub use crate::plan::{SwarmTaskProgress, VersionedPlan};

pub use self::await_members_state::pending_await_members_for_session;
#[cfg(test)]
pub(crate) use self::await_members_state::{
    PersistedAwaitMembersState, save_state as save_await_state_for_tests,
};
#[cfg(test)]
pub(crate) use self::reload_state::subscribe_reload_signal_for_tests;
pub use self::reload_state::{
    ReloadAck, ReloadPhase, ReloadSignal, ReloadState, ReloadWaitStatus, acknowledge_reload_signal,
    await_reload_handoff, clear_reload_marker, inspect_reload_wait_status, recent_reload_state,
    reload_marker_active, reload_marker_exists, reload_marker_path, reload_process_alive,
    reload_refusal, reload_state_summary, send_reload_signal, wait_for_reload_ack,
    wait_for_reload_handoff_event, write_reload_marker, write_reload_state,
};
use self::reload_state::{
    clear_reload_marker_if_stale_for_pid, publish_reload_socket_ready, reload_marker_policy,
};

pub(crate) use self::lifecycle::reserve_per_run_delivery;
pub use self::lifecycle::{
    configure_temporary_server, per_run_server_owner, restore_legacy_server_lifetime,
    temporary_server_enabled, use_local_resume_socket, use_per_run_socket,
};
#[cfg(unix)]
use self::socket::{acquire_daemon_lock_for, mark_close_on_exec};
pub use self::socket::{
    cleanup_socket_pair, connect_socket, debug_socket_path, default_socket_path, has_live_listener,
    is_server_ready, is_shared_socket, reap_stale_socket_if_dead, set_socket_path, socket_path,
    socket_path_is_custom, wait_for_server_ready,
};
#[cfg(unix)]
pub use self::socket::{daemon_lock_is_held, spawn_server_notify};
use self::socket::{signal_ready_fd, socket_has_live_listener};

mod runtime_support;
pub(crate) use self::util::server_has_newer_binary;
pub use self::util::{MANAGED_CLOUD_LIVE_RELOAD_MARKER, ServerIdentity};
use self::util::{
    debug_control_allowed, embedding_idle_unload_secs, git_common_dir_for, startable_reload_target,
    startup_headless_recovery_test_delay, swarm_id_for_dir, swarm_id_for_session,
};
pub(crate) use self::worker_revive::owned_session_agent;
pub(crate) use crate::util::run_blocking_io;
pub use runtime_support::pin_running_binary;
pub(crate) use runtime_support::thread_cpu_ms;

mod file_activity;
use self::file_activity::{
    FileActivityEntry, PendingFileActivityNotice, deliver_file_activity_notice,
    file_activity_display_path, file_activity_scope_label, format_file_activity_notice,
    parse_file_activity_line_range,
};

mod file_touch_service;
pub(crate) use self::file_touch_service::FileTouchService;

#[cfg(test)]
mod socket_tests;

#[cfg(test)]
mod startup_tests;

#[cfg(test)]
mod queue_tests;

#[cfg(test)]
mod file_activity_tests;

#[cfg(test)]
mod usage_limit_resume_tests;

mod headless_recovery;
#[cfg(test)]
mod headless_recovery_tests;
mod power_activity;
mod recovered_assignment;

#[cfg(test)]
#[path = "server/reload_marker_scope_tests.rs"]
mod reload_marker_scope_tests;

#[cfg(test)]
#[path = "server/idle_monitor_tests.rs"]
mod idle_monitor_tests;

use memory_monitor::heap_retention_policy;

/// Exit code when server shuts down due to idle timeout
pub const EXIT_IDLE_TIMEOUT: i32 = 44;

/// Ends a continuation whose place another message took. Never retry it.
pub const SUPERSEDED_CONTINUATION: &str = "Another message reached this session before the interrupted turn could continue. Your earlier message is in the conversation.";

mod instance;
pub use instance::Server;

pub use self::client_api::Client;
#[cfg(test)]
mod tests;
