// Purpose: Define backend events, connection state, remote read outcomes and the replay event contract.
// Invariants: Retain partially read frames across cancellations and abort the passive screen task when its feed drops.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend/controls.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// ├── crates/jcode-tui/src/tui/backend/event_state.rs
// ├── crates/jcode-tui/src/tui/backend/settings.rs
// ├── crates/jcode-tui/src/tui/backend/soft_interrupts.rs
// ├── crates/jcode-tui/src/tui/backend/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts.rs
// ├── crates/jcode-tui/src/tui/backend/startup_connection.rs
// ├── crates/jcode-tui/src/tui/backend/writer.rs
// ├── crates/jcode-tui/src/tui/backend_accounts.rs
// ├── crates/jcode-tui/src/tui/backend_auth.rs
// ├── crates/jcode-tui/src/tui/backend_cloud.rs
// ├── crates/jcode-tui/src/tui/backend_planning.rs
// ├── crates/jcode-tui/src/tui/backend_poll_policy.rs
// ├── crates/jcode-tui/src/tui/backend_protocol_io.rs
// ├── crates/jcode-tui/src/tui/backend_screen.rs
// ├── crates/jcode-tui/src/tui/backend_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_latency.rs
// ├── crates/jcode-tui/src/tui/remote_diff.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend.rs
// ├── ./crates/jcode-tui/src/tui/app/{agent_profiles.rs, auth_claude_cli_control.rs, auth_claude_cli_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{cloud_environment.rs, commands_compact.rs, commands_compact_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{compaction_notice_tests.rs, dialog_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, input_helpers_01.rs, jarvis.rs}
// ├── ./crates/jcode-tui/src/tui/app/{jarvis_listen.rs, prompt_history_switch.rs, provider_recovery_status_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote.rs, remote_effort_tests.rs, remote_followups.rs, remote_stall_guard_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, replay.rs, replay_export.rs, replay_export_tests.rs, replay_live.rs}
// ├── ./crates/jcode-tui/src/tui/app/{retained_contract_tests.rs, rewind.rs, run_shell_remote_execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tasks_dialog_stop.rs, tests_input_scroll.rs, tests_turn_finalization.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle.rs, usage_reset_tests.rs, usage_reset_widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/agent_profiles/{sources.rs} ./crates/jcode-tui/src/tui/app/auth_account_commands/{ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{poll.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/tests/{imports.rs}
// ├── ./crates/jcode-tui/src/tui/app/cloud_environment/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{auto_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{clipboard_paste_tests.rs, terminal_control_sequence_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{dispatch.rs, poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/{send.rs} ./crates/jcode-tui/src/tui/app/remote/{debug.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs, effort.rs, input_dispatch.rs, kv_cache_miss_tests.rs, latency.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{login_completion.rs, queue_recovery.rs, queued.rs, reconnect.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events.rs, server_events_event_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{ssh_sessions.rs, ssh_sessions_tests.rs, terminal.rs, tick.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{turn_identity_tests.rs, watchdog.rs, workspace.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/effort/{tests.rs} ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{split.rs, ssh_slash_tests.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{accounts.rs, client_commands.rs, enter.rs, key_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{model_commands.rs, planning_commands.rs, review_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{rewind.rs, session_commands.rs, tiers.rs, update.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/enter/{slash_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/key_events/{overlays.rs, shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests/{refresh_notices.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, connect.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{errors.rs, history.rs, progress.rs, runtime_command_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{session.rs, stream.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{session.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/turn_identity_tests/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_followups/{idle_send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{client_reload_safety.rs, history.rs, korean_input.rs, prepared_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{recall_cancellation.rs, reload.rs, submission.rs, swarm_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/{agent_completion.rs}
// ├── ./crates/jcode-tui/src/tui/app/replay/{events.rs, tests.rs} ./crates/jcode-tui/src/tui/app/run_shell/{execution.rs}
// ├── ./crates/jcode-tui/src/tui/app/serverless_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tasks_dialog_stop/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{agent_profile_commands.rs, attachment_redirect.rs, cache_prompt_accounting.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{chatgpt_web_efforts.rs, clear_runtime_state.rs, credentials_changed_resend.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{daemon_poke.rs, final_response_followup.rs, held_retry_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{idle_soft_interrupt_cancel.rs, input_image_provenance.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_image_selection.rs, interleave_images_guard.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_1685_bounded_auto_resume.rs, issue_497_copy_ctrl_c.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_699_ctrl_d_delete.rs, issue_832_remote_ctrl_k.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{issue_998_model_status_overlay.rs, jump_to_bottom.rs, live_api_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{merge_command.rs, native_citations.rs, plugin_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{prompt_history_peer_owner.rs, queued_commands.rs, recent_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{reload_recovery_replay.rs, remote_events_reload_04.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04_helpers_01.rs, remote_events_reload_05.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes.rs, remote_failover_routes_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_failover_routes_helpers_01.rs, remote_feedback_roles.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_header_hint_facts.rs, remote_model_picker_hotkeys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_startup_input_04.rs, rewind_checkpoint.rs, serverless_local_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{service_tier_dedup.rs, skill_startup.rs, smoothness_benchmark.rs, ssh_remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{state_model_poke_03.rs, swarm_plan_graph_inline.rs, swarm_plan_no_inline_graph.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_reset_tests.rs, todo_card.rs, tool_duration.rs, usage_limit_resume.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{usage_snapshot_corrections.rs, voice_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/agent_profile_commands/{profile_picker.rs, profile_sources.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/attachment_redirect/{redirect_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_yield.rs, provider_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_overlay_regressions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{accounts_persistent_workflow.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{remote_account_switch_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/{account_switch_retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/{clear_ack.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_image_provenance/{image_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_text_selection/{remote_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/live_api_cost/{call_settlement.rs, receipt_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_anchors.rs, reasoning_integrity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/{reload_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{connection_phases.rs, history_previews.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{interrupted_followups.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{part_01_additional_tests.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs, remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{remote_rewind.rs, token_usage_streaming.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{interrupt_delivery.rs, observe_tools.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{part_02.rs, tool_stream_rollback.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, history_panel_authority.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{invalid_tool_resumes.rs, overload_replay.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{part_02.rs, recovery_directives.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs, tier_reports.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{credential_breaker.rs, external_turns.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{guardrail_reroute.rs, remote_debug_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{remote_retry_policy.rs, split_requests.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_failover_routes/{fallback_offers.rs, route_confirmation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{account_acknowledgements.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_identity_lifecycle.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_header_hint_facts/{serverless_live_identity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{catalog_activity.rs, detailed_catalog.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{pending_model_switch.rs, picker_catalog_updates.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{composer_editing.rs, part_02.rs, speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_recovery/{remote_reconciliation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{panel_shortcuts.rs, typing_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{draft_undo.rs, remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{edit_expansion.rs, panel_close.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{reasoning_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{panel_image_preview.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_navigation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{prompt_history_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{out_of_credit_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_clear.rs, plan_events.rs, plan_margin.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_registry.rs, plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/{attempt_retries.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/voice_input/{voice_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/window_accounts_local/{account_preview.rs, account_responses.rs}
// ├── ./crates/jcode-tui/src/tui/app/window_account/{remote.rs} ./crates/jcode-tui/src/tui/backend/{connection_state.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{controls.rs, conversation.rs, event_state.rs, settings.rs, soft_interrupts.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{ssh_sessions.rs, startup_accounts.rs, startup_accounts_tests.rs}
// ├── ./crates/jcode-tui/src/tui/backend/{startup_connection.rs, writer.rs}
// ├── ./crates/jcode-tui/src/tui/backend/tests/{controls.rs, frames.rs} ./crates/jcode-tui/src/tui/{backend_accounts.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_auth.rs, backend_cloud.rs, backend_planning.rs, backend_planning_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{backend_poll_policy.rs, backend_protocol_io.rs, backend_screen.rs, backend_tests.rs, mod.rs}
// └── ./src/cli/{dispatch.rs} ./src/cli/tui_launch/{plain_client.rs}
//! Backend abstraction for TUI runtime transports.
//!
//! This module provides a unified interface for message processing across
//! local harnesses and server-backed remote clients.
//!
//! Also provides debug socket events for exposing full TUI state.

#[path = "backend_poll_policy.rs"]
mod poll_policy;
use poll_policy::{
    account_usage_poll_due, account_usage_poll_interval, remote_protocol_frame_exceeds_limit,
};

mod debug_events;
#[path = "backend_screen.rs"]
mod screen;
mod settings;
mod startup_accounts;
mod startup_connection;

pub use startup_accounts::{
    StartupAccounts, set_startup_account_pins, set_startup_accounts, take_startup_accounts,
};

mod soft_interrupts;
mod ssh_sessions;
pub(crate) use soft_interrupts::soft_interrupt_client_id;

pub use debug_events::{DebugEvent, DebugMessage};

#[path = "backend_planning.rs"]
mod planning;
#[path = "backend_protocol_io.rs"]
mod protocol_io;

use crate::protocol::{AuthChanged, FeatureToggle, HistoryBase, Request, ServerEvent};
use crate::server;
use crate::transport::{Stream, WriteHalf};
use crate::tui::remote_diff::RemoteDiffTracker;
use anyhow::Result;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;

fn subscribe_history_base(base: Option<HistoryBase>, ssh_remote: bool) -> Option<HistoryBase> {
    if ssh_remote {
        Some(HistoryBase::recent(128))
    } else {
        base
    }
}

/// Events emitted by backends during message processing
#[derive(Debug, Clone)]
pub enum BackendEvent {
    /// Text content delta from assistant
    TextDelta(String),

    /// Tool execution started
    ToolStart {
        id: String,
        name: String,
    },

    /// Tool input JSON delta
    ToolInput {
        delta: String,
    },

    /// Tool is about to execute (after input complete)
    ToolExec {
        id: String,
        name: String,
    },

    /// Tool execution completed
    ToolDone {
        id: String,
        name: String,
        output: String,
        is_error: bool,
    },

    /// Token usage update
    TokenUsage {
        input_tokens: u64,
        output_tokens: u64,
        cache_read_input_tokens: Option<u64>,
        cache_creation_input_tokens: Option<u64>,
    },

    /// Thinking started (extended thinking mode)
    ThinkingStart,

    /// Thinking ended
    ThinkingEnd,

    /// Thinking completed with duration
    ThinkingDone {
        duration_secs: f32,
    },

    /// Context compaction occurred
    Compaction {
        trigger: String,
        pre_tokens: u64,
    },

    /// Session ID assigned/updated
    SessionId(String),

    /// Message processing complete
    Done,

    /// Error occurred
    Error(String),

    /// Server is reloading (remote only)
    Reloading,

    /// Connection state changed
    Connected,
    Disconnected,
}

#[derive(Debug, Clone)]
pub enum RemoteDisconnectReason {
    PeerClosed,
    Io(String),
    Protocol(String),
}

#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "remote reads carry full server events directly to keep transport handling simple"
)]
pub enum RemoteRead {
    Event(ServerEvent),
    Disconnected(RemoteDisconnectReason),
}

/// Classification of a single decoded protocol line read from the server
/// stream. Used by [`RemoteConnection::next_event`] to keep the cancellation-
/// safe read loop readable. The event is boxed because [`ServerEvent`] is large.
enum LineOutcome {
    Event(Box<ServerEvent>),
    Skip,
    Disconnect(RemoteDisconnectReason),
}

/// Information about the backend's provider
#[derive(Debug, Clone)]
pub struct BackendInfo {
    pub provider_name: String,
    pub provider_model: String,
    pub mcp_servers: Vec<String>,
    pub skills: Vec<String>,
}

/// Remote connection to jcode server
pub struct RemoteConnection {
    reader: BufReader<crate::transport::ReadHalf>,
    writer: Arc<Mutex<WriteHalf>>,
    /// FIFO outbound queue drained by a dedicated writer task. The UI event
    /// loop must never await socket writes: if the daemon's receive buffer is
    /// full while the daemon is itself blocked writing to us, awaiting the
    /// write here would stop us reading and deadlock both ends.
    outbound: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<OutboundWrite>>>,
    /// Queued writes not yet flushed. When a backlog exists, senders do not
    /// wait for their own write result at all.
    outbound_pending: Arc<std::sync::atomic::AtomicUsize>,
    _dummy_peer: Option<Stream>,
    session_id: Option<String>,
    cloud_authority: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    screen_feed: Option<ScreenFeed>,
    pub(crate) jarvis_tools_configured: bool,
    // Remember the submitted mode, not the possibly changed preference at ack time.
    pub(crate) local_tools_request: Option<(u64, bool)>,
    cloud_callbacks: Vec<tokio::task::AbortHandle>,
    client_instance_id: Option<String>,
    next_request_id: u64,
    pending_runtime_commands: std::collections::HashSet<u64>,
    // Bootstrap Done is not turn completion. Retain ids for duplicate acks.
    control_done_ids: std::sync::Mutex<std::collections::VecDeque<u64>>,
    deferred_events: std::collections::VecDeque<ServerEvent>,
    request_timings: super::cloud_latency::RequestTimings,
    tool_diff: RemoteDiffTracker,
    /// Bytes pulled from the socket that have not yet been split into complete
    /// newline-delimited protocol lines. This buffer is persistent across
    /// `next_event` calls so a future cancelled by a `tokio::select!` peer
    /// branch never loses partially-read bytes.
    read_buffer: Vec<u8>,
    /// First byte in `read_buffer` that has not yet been checked for a newline.
    ///
    /// Large History events can be tens of megabytes and arrive over thousands
    /// of socket reads. Searching from byte zero after every read makes framing
    /// quadratic and eventually backpressures the server writer. Keeping this
    /// cursor makes each received byte participate in at most one newline scan.
    read_buffer_scan_start: usize,
    #[cfg(test)]
    protocol_bytes_scanned: usize,
    has_loaded_history: bool,
    /// The connected server accepts `Request::ClientFocus`. Learned from its
    /// Pong, so an older server is never sent a request it would reject.
    server_accepts_focus: bool,
    /// Older servers ignore `Request::Compact.focus` and would compact unfocused.
    pub(crate) server_accepts_compact_focus: bool,
    /// Older servers reject checkpoint list/restore requests.
    server_accepts_rewind: bool,
    /// A hot-reloaded composer can still be talking to an image-only daemon.
    server_accepts_video: Option<bool>,
    /// Last (focused, hidden) state reported to this server, if any.
    reported_focus: Option<(bool, bool)>,
    last_account_usage_poll: Option<Instant>,
    call_output_tokens_seen: u64,
}

const DETACHED_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest a request send waits for its own write result before returning.
const OUTBOUND_RESULT_WAIT: Duration = Duration::from_millis(250);
type OutboundWrite = (
    Vec<u8>,
    tokio::sync::oneshot::Sender<std::result::Result<(), String>>,
);
const MAX_STRAY_REMOTE_PROTOCOL_LINES: usize = 32;
/// Hard cap for one newline-delimited server event. History events can be large
/// because they may contain images, but an authenticated or compromised peer
/// must not be able to grow the client process without bound.
const MAX_REMOTE_PROTOCOL_FRAME_BYTES: usize = 256 * 1024 * 1024;
/// Capacity above which the persistent `read_buffer` is considered oversized
/// once its backlog drains. A single multi-megabyte protocol line (e.g. a
/// `History` event with embedded images) would otherwise pin that capacity
/// for the lifetime of the connection.
const READ_BUFFER_SHRINK_THRESHOLD: usize = 256 * 1024;
/// Capacity retained after shrinking an oversized `read_buffer`. Comfortably
/// above typical streaming line sizes so steady-state traffic never causes
/// grow/shrink thrash.
const READ_BUFFER_RETAIN_CAPACITY: usize = 64 * 1024;

/// Usage poll period for a window the user is looking at.
const ACCOUNT_USAGE_POLL: Duration = Duration::from_secs(30);
/// Usage poll period for an unfocused window. The quota display there is not
/// being read, and focusing the window polls on the next tick. With 34 parked
/// clients the 30s poll alone sent the shared server a request every second.
const ACCOUNT_USAGE_POLL_UNFOCUSED: Duration = Duration::from_secs(300);

pub(crate) trait RemoteEventState {
    fn finish_local_tools_request(&mut self, _id: u64, _accepted: bool) -> Option<bool> {
        None
    }
    /// Replay has no outstanding control requests. Live connections track IDs.
    fn finish_runtime_command(&mut self, _id: u64) -> bool {
        false
    }

    fn handle_tool_start(&mut self, id: &str, name: &str);
    fn handle_tool_input(&mut self, id: Option<&str>, delta: &str);
    fn get_tool_input(&self, id: &str) -> serde_json::Value;
    fn handle_tool_exec(&mut self, id: &str, name: &str);
    fn handle_tool_done(&mut self, id: &str, name: &str, output: &str) -> String;
    /// Drop just this call's state without reading files or rendering a local diff.
    fn discard_tool(&mut self, id: &str);
    // Replays deliberately do not use wall-clock time: playback speed is arbitrary.
    fn take_tool_duration(&mut self, _id: &str) -> Option<f32> {
        None
    }
    fn clear_pending(&mut self);
    fn call_output_tokens_seen(&mut self) -> &mut u64;
    fn reset_call_output_tokens_seen(&mut self);
    fn set_session_id(&mut self, id: String);
    fn has_loaded_history(&self) -> bool;
    fn mark_history_loaded(&mut self);
}

#[derive(Default)]
pub(crate) struct ReplayRemoteState {
    tool_diff: RemoteDiffTracker,
    call_output_tokens_seen: u64,
}

struct ScreenFeed {
    session: String,
    task: tokio::task::JoinHandle<()>,
    latest: tokio::sync::watch::Receiver<Option<crate::protocol::ScreenSnapshot>>,
    acknowledged: tokio::sync::watch::Sender<u64>,
}
impl Drop for ScreenFeed {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl RemoteConnection {
    pub(crate) fn stop_screen_context(&mut self) {
        self.screen_feed = None;
    }
}

pub(crate) fn take_subscribe_account_fields() -> (Vec<(String, String)>, bool) {
    (Vec::new(), true)
}
#[path = "backend_auth.rs"]
mod auth;
#[path = "backend_cloud.rs"]
mod cloud;

mod connection_state;
mod controls;
mod conversation;
mod writer;

#[path = "backend/event_state.rs"]
mod event_state;

#[path = "backend_accounts.rs"]
mod accounts;

#[cfg(test)]
#[path = "backend_tests.rs"]
mod tests;
