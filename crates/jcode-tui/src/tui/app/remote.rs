// Purpose: Expose remote loop entry points and share connection outcomes and composer shortcuts.
// Invariants: Keep Ctrl+Shift+K reserved for scrolling and only consume Ctrl+K when a draft exists.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_events.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/held_network.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/queued.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_host.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_plan_core.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_status_core.rs
// ├── crates/jcode-tui/src/tui/app/remote/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote/watchdog.rs
// ├── crates/jcode-tui/src/tui/app/remote/workspace.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/remote_scroll_delta.rs
// ├── crates/jcode-tui/src/tui/app/remote_stall_guard_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_status_serialization_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/session_persistence.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/interleave_images_guard.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_832_remote_ctrl_k.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_998_model_status_overlay.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// ├── crates/jcode-tui/src/tui/app/tests/queued_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/reload_recovery_replay/reload_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_classification.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/debug_frames.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// └── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
pub(super) mod effort;
use effort::forward_pending_reasoning_effort;

pub(super) use server_event_handlers::handle_disconnect;
#[path = "remote_scroll_delta.rs"]
mod scroll_delta;
// Keyboard deltas stay in input_dispatch (fork layout); only the mouse helper comes from here.
use scroll_delta::mouse_scroll_delta;

use super::{
    App, DisplayMessage, MAX_TURN_HOLD_SECS, PendingReloadReconnectStatus, ProcessingStatus,
    RemoteResumeActivity, SendAction, auth::auth_muse_helpers, ctrl_bracket_fallback_to_esc, input,
    parse_rate_limit_error, remote_notifications::present_swarm_notification,
    spawn_in_new_terminal,
};
#[path = "remote_followups.rs"]
mod followups;
pub(super) use followups::process_remote_followups;

use crate::bus::BusEvent;
use crate::message::ToolCall;
use crate::protocol::{ServerEvent, TranscriptMode};
use crate::tui::backend::{RemoteConnection, RemoteDisconnectReason, RemoteEventState, RemoteRead};
use anyhow::Result;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
};
use ratatui::{DefaultTerminal, Terminal, backend::Backend};
use std::time::{Duration, Instant};

use super::auth::auth_events::{
    auth_changed_event_for_login_provider, auth_provider_hint_for_login_provider,
};

mod held_network;
#[cfg(test)]
pub(super) use held_network::wait_for_held_network_with;
pub(super) use held_network::{sync_held_network_wait, wait_for_held_network};
mod input_dispatch;
use input_dispatch::key_scroll_delta;
mod key_handling;
mod latency;
mod login_completion;
pub(super) mod queue_recovery;
mod reconnect;
mod server_event_handlers;
mod server_events;
mod session_persistence;
mod ssh_host;
pub(super) mod ssh_sessions;
mod swarm_plan_core;
mod swarm_status_core;
pub(super) mod turn_identity;
mod workspace;

#[cfg(test)]
pub(super) use key_handling::reload_stale_remote_server_before_update;
use queue_recovery::{
    recover_local_interleave_to_queue, recover_rejected_queued_continuation,
    recover_stranded_soft_interrupts, recover_undelivered_queued_continuation,
};
// Re-export for sibling modules and tests that access reconnect state and helpers
// through `super::remote::*` without reaching into private submodules directly.
pub(crate) use reconnect::announce_serverless_connected;
#[allow(unused_imports)]
pub(super) use reconnect::{
    ConnectOutcome, PostConnectOutcome, ReloadReconnectHints, RemoteRunState, connect_with_retry,
    finalize_reload_reconnect, handle_post_connect, queue_reload_continuation_once,
    reload_handoff_active, should_allow_reconnect_takeover, should_use_same_session_fast_path,
};
use reconnect::{format_disconnect_reason, reconnect_status_message};
use session_persistence::{
    persist_remote_session_metadata, persist_replay_display_message, persist_swarm_plan_snapshot,
    persist_swarm_status_snapshot,
};
use workspace::{handle_workspace_command, handle_workspace_navigation_key};

// Re-export remote input dispatch helpers for sibling modules/tests.
#[allow(unused_imports)]
pub(super) use input_dispatch::{
    apply_remote_transcript_event, apply_transcript_event, begin_remote_send,
    begin_remote_send_with_origin, begin_remote_split_launch, finish_remote_split_launch,
    history_matches_pending_startup_prompt, restore_prepared_remote_input,
    route_prepared_input_to_new_remote_session, stage_turn_for_remote_tick_loop,
    submit_prepared_remote_input, submit_remote_slash_input, submit_remote_voice_transcript,
    submit_typed_remote_input, submit_voice_transcript,
};
pub(super) use key_handling::{
    handle_remote_char_input, handle_remote_key, handle_remote_key_event, send_interleave_now,
};
pub(super) use latency::handle_server_event;

const CONNECTION_MESSAGE_TITLE: &str = "Connection";
const RELOAD_MARKER_MAX_AGE: Duration = Duration::from_secs(30);
const MAX_AUTO_SERVER_RELOADS: u32 = 3;

fn handle_ctrl_kill_to_end(app: &mut App, code: KeyCode, modifiers: KeyModifiers) -> bool {
    // Match the local draft semantics before remote navigation can claim Ctrl+K.
    // Ctrl+Shift+K remains reserved for scrolling.
    if modifiers.contains(KeyModifiers::CONTROL)
        && !modifiers.contains(KeyModifiers::SHIFT)
        && matches!(code, KeyCode::Char('k'))
        && !app.input.is_empty()
    {
        input::delete_input_to_end(app);
        return true;
    }

    false
}

pub(super) enum RemoteEventOutcome {
    Continue,
    Reconnect,
    Quit,
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "remote_status_serialization_tests.rs"]
mod status_serialization_tests;

#[cfg(test)]
#[path = "remote_stall_guard_tests.rs"]
mod stall_guard_tests;

mod debug;
mod disconnected;
mod dispatch;
mod queued;
mod retry;
mod terminal;
mod tick;
mod watchdog;
pub(super) use debug::{
    check_debug_command, debug_command_needs_current_frame, handle_debug_command,
};
#[cfg(test)]
pub(super) use disconnected::handle_disconnected_key;
#[cfg(test)]
pub(super) use disconnected::handle_disconnected_key_event;
use disconnected::handle_terminal_event_while_disconnected;
pub(super) use dispatch::{handle_bus_event, handle_remote_event};
use queued::{
    dispatch_pending_server_reload, hosted_reload_delay, note_startup_submit_deferred,
    run_next_queued_remote_command,
};
pub(super) use retry::dispatch_due_remote_retry;
#[cfg(test)]
pub(super) use retry::held_user_turn_resend_notice;
use retry::{fail_pending_automatic_failover, restore_unconfirmed_model_switch_prompts};
#[cfg(test)]
use terminal::apply_terminal_event;
pub(super) use terminal::handle_terminal_event;
pub(super) use tick::handle_tick;
pub(super) use watchdog::detect_and_cancel_stall;
#[cfg(test)]
use watchdog::{
    QUEUED_FOLLOWUP_STARVATION_TIMEOUT, REMOTE_HISTORY_RECOVERY_MAX_ATTEMPTS,
    format_stall_duration, stall_timeout,
};
use watchdog::{detect_starved_queued_followup, recover_stuck_remote_history};
