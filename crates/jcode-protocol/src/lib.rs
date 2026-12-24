//! Purpose: Expose the shared client-server protocol and register its focused payload modules.
//! Invariants: Public root paths and newline JSON wire contracts remain compatible with existing clients.
//! Outbound module/file tree:
//! crates/jcode-protocol/src/lib.rs
//! ├── crates/jcode-applet-types/src/lib.rs
//! ├── crates/jcode-batch-types/src/lib.rs
//! ├── crates/jcode-message-types/src/lib.rs
//! ├── crates/jcode-plan/src/lib.rs
//! ├── crates/jcode-protocol/src/auth_identity.rs
//! ├── crates/jcode-protocol/src/builtin_commands.rs
//! ├── crates/jcode-protocol/src/comm_format.rs
//! ├── crates/jcode-protocol/src/command/mod.rs
//! ├── crates/jcode-protocol/src/history.rs
//! ├── crates/jcode-protocol/src/notifications.rs
//! ├── crates/jcode-protocol/src/plan_status.rs
//! ├── crates/jcode-protocol/src/planning_mode_tests.rs
//! ├── crates/jcode-protocol/src/protocol_memory.rs
//! ├── crates/jcode-protocol/src/protocol_tests.rs
//! ├── crates/jcode-protocol/src/screen.rs
//! ├── crates/jcode-protocol/src/services/mod.rs
//! ├── crates/jcode-protocol/src/swarm_status.rs
//! ├── crates/jcode-protocol/src/transport.rs
//! ├── crates/jcode-protocol/src/usage.rs
//! ├── crates/jcode-protocol/src/wire.rs
//! ├── crates/jcode-selfdev-types/src/lib.rs
//! ├── crates/jcode-session-types/src/lib.rs
//! ├── crates/jcode-side-panel-types/src/lib.rs
//! ├── external: serde [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-protocol/src/lib.rs
//! ├── ./crates/jcode-app-core/src/ambient/{runner_delivery.rs, runner_live_delivery_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{background_notification_tests.rs, background_progress.rs}
//! ├── ./crates/jcode-app-core/src/server/{background_task_event_tests.rs, background_tasks.rs, background_wake.rs}
//! ├── ./crates/jcode-app-core/src/server/{background_wake_tests.rs, checkpoint_tool_tests.rs, client_actions.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_actions_metadata_tests.rs, client_actions_part_01_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_actions_part_02_tests.rs, client_actions_part_03_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_actions_resume_tests.rs, client_api.rs, client_checkpoint.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_checkpoint_assistant_tests.rs, client_checkpoint_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_comm_channels.rs, client_comm_context.rs, client_comm_message.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_comm_routing_tests.rs, client_comm_swarms.rs, client_comm_target_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_comm_targets.rs, client_comm_tests.rs, client_compaction.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_completion.rs, client_disconnect_cleanup.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_disconnect_grace_tests.rs, client_event_control.rs, client_input_shell.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_interrupt.rs, client_lifecycle.rs, client_lifecycle_cancel_resume_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_catalog_dedup_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_daemon_continuation_socket_tests.rs, client_lifecycle_logging.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_metadata_tests.rs, client_lifecycle_part_01_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_02_tests.rs, client_lifecycle_part_03_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_part_04_tests.rs, client_lifecycle_part_05_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_socket_tests.rs, client_lifecycle_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_lifecycle_wake_tests.rs, client_lightweight_control.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_memory_extraction.rs, client_notify.rs, client_processing.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_response_capability_tests.rs, client_response_registry_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_resume_all.rs, client_session.rs, client_session_mcp.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_session_tests.rs, client_settings.rs, client_state.rs, client_state_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_subscribe_context.rs, client_target_attach_tests.rs, client_transfer.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_turn_controls.rs, client_turn_execution.rs, client_turn_runner.rs}
//! ├── ./crates/jcode-app-core/src/server/{client_writer.rs, connection_metadata.rs, cycle_model.rs, feedback_role_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{gateway_consent_tests.rs, lightweight_member.rs, lightweight_messaging.rs}
//! ├── ./crates/jcode-app-core/src/server/{lightweight_work.rs, live_wake_tests.rs, mobile_local.rs, mobile_local_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{reload_recovery_shutdown.rs, reload_recovery_turns.rs, reload_tests.rs}
//! ├── ./crates/jcode-app-core/src/server/{subscription_mcp_rebind.rs, tests.rs, transport_events.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{agent_profile.rs, agent_task.rs, continuations.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{control_requests.rs, interrupt_failures.rs, mcp_controls.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{profile_validation.rs, provisional_session.rs, reattach.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{runtime_usage.rs, sdk_callbacks.rs, shutdown_recovery.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{shutdown_recovery_replays.rs, socket_turns.rs}
//! ├── ./crates/jcode-app-core/src/server/client_lifecycle_tests/{stream_coalescing.rs, system_prompt.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session/{attachment.rs, clear.rs, reload_request.rs, restore.rs, resume.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session/{subscribe.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/{clear.rs, concurrency.rs, reload_signals.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{attach_without_local_history.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{busy_existing_attach.rs, different_client_attach.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{live_events_before_history.rs, multiple_live_attach.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{reconnect_takeover_with_history.rs}
//! ├── ./crates/jcode-app-core/src/server/client_session_tests/resume/{same_client_takeover.rs}
//! ├── ./crates/jcode-app-core/src/server/client_state/{catalog.rs, history.rs, history_window.rs, live_history.rs}
//! ├── ./crates/jcode-app-core/src/server/client_state_tests/{account_pins.rs, discovery.rs, history_delta.rs}
//! ├── ./crates/jcode-app-core/src/server/client_state_tests/{history_snapshot.rs, model_catalog.rs}
//! ├── ./crates/jcode-base/src/{protocol.rs, session_telemetry.rs}
//! ├── ./crates/jcode-base/src/provider/tests/{account_routing_pool.rs} ./crates/jcode-protocol/src/{protocol_memory.rs}
//! ├── ./crates/jcode-protocol/src/{wire.rs} ./crates/jcode-protocol/src/protocol_tests/{history_events.rs, misc_events.rs}
//! ├── ./crates/jcode-protocol/src/wire/{agent_requests.rs, session_requests.rs}
//! ├── ./crates/jcode-protocol/src/wire/events/{control_events.rs, session_events.rs}
//! ├── ./crates/jcode-serverless/src/gateway/cancellation/{live_progress.rs}
//! ├── ./crates/jcode-tui/src/tui/app/auth/{auth_events.rs} ./crates/jcode-tui/src/tui/app/{auth_claude_cli_control.rs}
//! ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli_tests.rs, commands_compact_tests.rs}
//! ├── ./crates/jcode-tui/src/tui/app/{inline_interactive_model_options_tests.rs, provider_recovery_status_tests.rs}
//! ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{session.rs, transcript.rs}
//! ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_reports.rs, cache_yield.rs}
//! ├── ./crates/jcode-tui/src/tui/app/tests/input_text_selection/{remote_selection.rs}
//! └── ./crates/jcode-tui/src/tui/app/voice_input/{preview.rs} ./src/cli/commands/tests/{session_routing.rs}

use serde::{Deserialize, Serialize};

mod auth_identity;
pub mod builtin_commands;
mod comm_format;
pub mod command;
mod history;
#[path = "protocol_memory.rs"]
mod memory_snapshots;
mod notifications;
mod plan_status;
mod screen;
pub mod services;
mod swarm_status;
mod transport;
mod wire;

pub use auth_identity::{
    AuthChanged, AuthCredentialSource, AuthMethod, AuthProviderId, CatalogNamespace,
    ProviderOAuthEmail, RuntimeProviderKey,
};
pub use comm_format::*;
pub use history::{
    HistoryBase, HistoryFingerprinter, HistoryMessage, HistoryMessageRef,
    RECENT_HISTORY_MARKER_PREFIX, history_images_fingerprint, history_prefix_fingerprint,
};
pub use jcode_message_types::ask_user::{AskUserAnswer, AskUserOption, AskUserQuestion};
pub use jcode_session_types::{
    RewindCheckpoint, RewindMode, RewindResult, RewindTargetKind, TurnStopReason,
};
pub use memory_snapshots::{
    MemoryActivitySnapshot, MemoryPipelineSnapshot, MemoryStateSnapshot, MemoryStepResultSnapshot,
    MemoryStepStatusSnapshot,
};
pub use notifications::{FeatureToggle, NotificationType};
pub use plan_status::PlanGraphStatus;
pub use screen::*;
pub use swarm_status::{
    AgentInfo, AgentStatusSnapshot, AwaitedMemberStatus, ContextEntry, SessionActivitySnapshot,
    SwarmChannelInfo, SwarmInfo, SwarmLiveStatus, SwarmMemberRuntime, SwarmMemberStatus,
    SwarmTodoItem, SwarmToolIntent, SwarmToolProgress, ToolCallSummary,
};
pub use transport::{decode_request, encode_event, encode_event_into};
pub use wire::{
    AccountUsageRecovery, AccountUsageSnapshot, AccountUsageWindow, Request, ServerEvent,
    SessionAccountInfo, SessionToolConfig, SessionToolDefinition, TurnIdentity,
    UsageRecoveryCursor,
};

// The existing wire module consumes these imports through its parent scope.
use jcode_batch_types::BatchProgress;
use jcode_message_types::InputShellResult;
use jcode_plan::PlanItem;
use jcode_side_panel_types::{SidePanelSnapshot, snapshot_is_empty};

fn applets_is_empty(applets: &jcode_applet_types::AgentApplets) -> bool {
    applets.instances.is_empty()
}

fn default_model_direction() -> i8 {
    1
}

/// `Pong.capabilities` entry of servers that accept `Request::ClientFocus`.
pub const CLIENT_FOCUS_CAPABILITY: &str = "client_focus";
/// The daemon distinguishes videos from still images in MIME-tagged `images` pairs.
pub const VIDEO_INPUT_CAPABILITY: &str = "video_input.v1";
/// `Pong.capabilities` entry of servers that apply `Request::Compact.focus`.
pub const COMPACT_FOCUS_CAPABILITY: &str = "compact_focus";

pub type ReloadRecoverySnapshot = jcode_selfdev_types::ReloadRecoveryDirective;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptMode {
    Insert,
    Append,
    Replace,
    #[default]
    Send,
}

/// Push-to-talk state captured outside the TUI, shown in the target status line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum VoiceActivity {
    /// Microphone open. RMS levels run oldest first. Live is the partial transcript.
    Recording {
        #[serde(default)]
        elapsed_ms: u64,
        #[serde(default)]
        levels: Vec<f32>,
        #[serde(default)]
        live: String,
    },
    /// Key released, waiting for the final transcript.
    Transcribing {
        #[serde(default)]
        live: String,
    },
    /// Capture ended. Clears the indicator.
    Idle,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommDeliveryMode {
    Notify,
    Interrupt,
    Wake,
}

mod usage;
pub use usage::{TokenUsageTotals, UsagePricingStatus};

#[cfg(test)]
mod planning_mode_tests;

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;

pub use swarm_status::{TURN_STEP_DETAIL_PREFIX, parse_turn_step_detail, turn_step_detail};
