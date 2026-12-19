// Purpose: Update turn activity and route accepted server events to their owning handlers.
// Invariants: Keep passive telemetry from waking idle sessions and count reasoning as visible only when displayed.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/runtime_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/activity_notice.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/cache_miss.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/collaboration.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history_dedup_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history_fingerprint.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_command_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/usage.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/swarm_plan_core.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/render_state.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
mod control_replies;
mod model_changed;
#[path = "server_events/runtime_identity.rs"]
mod runtime_identity;
pub(super) use runtime_identity::record_auto_reload_attempt;
use runtime_identity::{
    auto_reload_loop_guard_tripped, clear_auto_reload_loop_guard, client_release_version,
    server_release_is_older_than_client, should_defer_history_for_runtime_identity,
};
#[cfg(test)]
use runtime_identity::{
    auto_reload_loop_guard_tripped_at, format_next_auto_reload_loop_guard, parse_release_semver,
    should_defer_history_for_runtime_identity_with_allow,
};

use super::*;
#[path = "server_events_event_dispatch.rs"]
mod event_dispatch;
pub(in crate::tui::app) use event_dispatch::handle_server_event;

#[cfg(test)]
#[path = "turn_identity_tests.rs"]
mod turn_identity_tests;

use crate::tool::selfdev::ReloadContext;
use crate::tui::TuiState;
use crate::tui::app as app_mod;
use crate::tui::app::remote::input_dispatch::restore_pending_startup_prompt_echo;
use crate::tui::app::remote::swarm_plan_core::RemoteSwarmPlanSnapshot;
use crate::tui::app::remote::swarm_status_core::swarm_status_transition_notice;
use crate::tui::app::{KvCacheMissReason, KvCacheMissSample};

#[cfg(test)]
#[path = "kv_cache_miss_tests.rs"]
mod kv_cache_miss_tests;

#[path = "server_events/cache_miss.rs"]
mod cache_miss;
use cache_miss::handle_kv_cache_miss;
#[cfg(test)]
#[path = "runtime_identity_tests.rs"]
mod runtime_identity_tests;

#[path = "server_events/history_fingerprint.rs"]
mod history_fingerprint;
#[cfg(test)]
use history_fingerprint::AppliedHistoryFingerprint;
use history_fingerprint::{
    history_images_match_retained, history_payload_fingerprint, last_applied_history_fingerprint,
    record_applied_history_fingerprint, should_skip_identical_history_payload,
};
#[cfg(test)]
#[path = "server_events/history_dedup_tests.rs"]
mod history_dedup_tests;

mod actions;
mod catalog;
mod collaboration;
mod errors;
mod history;
mod injections;
mod notifications;
mod progress;
mod session;
mod stream;
mod terminal;
mod usage;
use session::reset_session_usage;
fn handle_server_event_inner(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
    usage_recovery: Option<crate::protocol::UsageRecoveryCursor>,
) -> bool {
    // Pure presence/catalog/telemetry traffic must not defeat a 30-minute idle
    // period. Every other event may mutate the transcript or start active work.
    if !matches!(
        &event,
        ServerEvent::Pong { .. }
            | ServerEvent::Ack { .. }
            | ServerEvent::SwarmStatus { .. }
            | ServerEvent::SidePanelState { .. }
            | ServerEvent::Todos { .. }
            | ServerEvent::AccountUsage { .. }
            | ServerEvent::ModelUsageUpdated { .. }
            | ServerEvent::AvailableModelsUpdated { .. }
            | ServerEvent::MemoryActivity { .. }
            | ServerEvent::McpReady { .. }
            | ServerEvent::McpStatus { .. }
    ) {
        let reason = match &event {
            ServerEvent::History { .. } => "server_history",
            ServerEvent::SidePaneImages { .. } => "server_images",
            ServerEvent::SwarmPlan { .. } => "server_swarm_plan",
            ServerEvent::Notification { .. } => "server_notification",
            ServerEvent::ModelChanged { .. } => "server_model_changed",
            ServerEvent::AgentModelsChanged { .. } => "server_agent_models_changed",
            _ => "server_event",
        };
        app.wake_idle_hibernation_for(reason);
    }
    // Control responses are transcript notices, never conversation-turn activity.
    if let ServerEvent::RuntimeCommandResult {
        id,
        command,
        data,
        message,
    } = event
    {
        remote.finish_runtime_command(id);
        if command == "background_cancel" {
            app.set_status_notice(message);
            return true;
        }
        if command == "poke"
            && let Some(enabled) = data["poke_enabled"].as_bool()
        {
            app.auto_poke_incomplete_todos = enabled;
            app.auto_poke_default_on = enabled;
        }
        app.push_display_message(DisplayMessage::system(message));
        return true;
    }

    // Request-scoped terminals cannot settle a different locally owned turn.
    // Resumed observer turns have no request ID and retain legacy settlement.
    if let ServerEvent::Done { id } | ServerEvent::Error { id, .. } = &event
        && app.current_message_id.is_some_and(|current| current != *id)
        && app.pending_agent_model_request_id != Some(*id)
        && !matches!(
            &event,
            ServerEvent::Error {
                server_resumes: true,
                ..
            }
        )
    {
        crate::logging::debug(&format!(
            "Ignoring unrelated terminal id={} while current_message_id={:?}",
            id, app.current_message_id
        ));
        return false;
    }

    let eager_stream_redraw = !crate::perf::tui_policy().enable_decorative_animations;
    if app.is_processing {
        app.last_stream_activity = Some(Instant::now());
    }

    let had_remote_resume_activity = app.remote_resume_activity.is_some();

    // A turn can start in this session without this client sending a message:
    // swarm wake delivery, background-task wakes, scheduled tasks, resume-all,
    // or another window attached to the same session. When live turn-stream
    // events arrive while this client thinks the session is idle, adopt the
    // turn so the status line/spinner reflect the in-progress work and the
    // terminal Done/Error event can settle it like a resumed remote turn.
    let externally_started_turn_event = app.current_message_id.is_none()
        && !app.is_processing
        && matches!(
            &event,
            ServerEvent::TextDelta { .. }
                | ServerEvent::TextReplace { .. }
                | ServerEvent::TextSuffixReplace { .. }
                | ServerEvent::ReasoningDelta { .. }
                | ServerEvent::ReasoningDone { .. }
                | ServerEvent::ToolStart { .. }
                | ServerEvent::ToolInput { .. }
                | ServerEvent::ToolExec { .. }
                | ServerEvent::ToolDone { .. }
                | ServerEvent::BatchProgress { .. }
                | ServerEvent::ConnectionPhase { .. }
                | ServerEvent::StatusDetail { .. }
        );
    if app.restored_failed_input.is_some()
        && matches!(
            &event,
            ServerEvent::TextDelta { .. }
                | ServerEvent::TextReplace { .. }
                | ServerEvent::TextSuffixReplace { .. }
                | ServerEvent::ReasoningDelta { .. }
                | ServerEvent::ToolStart { .. }
                | ServerEvent::ToolInput { .. }
                | ServerEvent::ToolExec { .. }
                | ServerEvent::ToolDone { .. }
                | ServerEvent::BatchProgress { .. }
        )
    {
        app.withdraw_restored_failed_input_on_resume();
    }
    if externally_started_turn_event {
        app.streaming.response_output.reset();
        crate::logging::info(
            "Adopting externally started turn: stream event received while idle with no current_message_id",
        );
        app.is_processing = true;
        if app.processing_started.is_none() {
            app.processing_started = Some(Instant::now());
        }
        app.last_stream_activity = Some(Instant::now());
    }

    if matches!(
        &event,
        ServerEvent::TextDelta { .. }
            | ServerEvent::TextReplace { .. }
            | ServerEvent::TextSuffixReplace { .. }
            | ServerEvent::ReasoningDelta { .. }
            | ServerEvent::ReasoningDone { .. }
            | ServerEvent::ToolStart { .. }
            | ServerEvent::ToolInput { .. }
            | ServerEvent::ToolExec { .. }
            | ServerEvent::ToolDone { .. }
            | ServerEvent::SidePaneImages { .. }
            | ServerEvent::GeneratedImage { .. }
            | ServerEvent::BatchProgress { .. }
            | ServerEvent::TokenUsage { .. }
            | ServerEvent::KvCacheRequest { .. }
            | ServerEvent::ConnectionType { .. }
            | ServerEvent::ConnectionPhase { .. }
            | ServerEvent::StatusDetail { .. }
            | ServerEvent::MessageEnd { .. }
            | ServerEvent::RetryRollback { .. }
            | ServerEvent::UpstreamProvider { .. }
            | ServerEvent::Interrupted
            | ServerEvent::Done { .. }
            | ServerEvent::Error { .. }
    ) {
        app.remote_resume_activity = None;
    }

    let call_output_tokens_seen = remote.call_output_tokens_seen();

    // Remember that this send already put model output on screen, so an
    // overload failure after it is not answered with a full-turn resend.
    // Reasoning only counts when it is displayed: hidden reasoning shows the
    // user nothing, so a resend cannot duplicate anything on screen.
    let shows_output = match &event {
        ServerEvent::TextDelta { .. }
        | ServerEvent::TextReplace { .. }
        | ServerEvent::ToolStart { .. } => true,
        ServerEvent::ReasoningDelta { .. } => crate::config::config().display.reasoning_enabled(),
        _ => false,
    };
    if shows_output {
        app.remote_turn_streamed_output = true;
    }

    match event {
        ServerEvent::TextDelta { .. }
        | ServerEvent::TextReplace { .. }
        | ServerEvent::TextSuffixReplace { .. }
        | ServerEvent::ReasoningDelta { .. }
        | ServerEvent::ReasoningDone { .. }
        | ServerEvent::ToolStart { .. }
        | ServerEvent::ToolInput { .. }
        | ServerEvent::ToolExec { .. }
        | ServerEvent::ToolDone { .. }
        | ServerEvent::GeneratedImage { .. }
        | ServerEvent::BatchProgress { .. }
        | ServerEvent::KvCacheMiss { .. } => {
            stream::handle(app, event, remote, eager_stream_redraw)
        }
        ServerEvent::TokenUsage { .. } => {
            usage::handle(app, event, call_output_tokens_seen, eager_stream_redraw)
        }
        ServerEvent::KvCacheRequest { .. }
        | ServerEvent::ConnectionType { .. }
        | ServerEvent::Pong { .. }
        | ServerEvent::ConnectionPhase { .. }
        | ServerEvent::StatusDetail { .. }
        | ServerEvent::ServiceTierReported { .. }
        | ServerEvent::TextDone
        | ServerEvent::MessageEnd { .. }
        | ServerEvent::RetryRollback { .. }
        | ServerEvent::UpstreamProvider { .. }
        | ServerEvent::AgentModelsChanged { .. }
        | ServerEvent::BackgroundToolResult { .. }
        | ServerEvent::Ack { .. }
        | ServerEvent::SoftInterruptsCancelled { .. } => {
            progress::handle(app, event, remote, eager_stream_redraw)
        }
        ServerEvent::Interrupted
        | ServerEvent::ProviderGuardrail { .. }
        | ServerEvent::TurnState { .. }
        | ServerEvent::TurnStarted { .. }
        | ServerEvent::TurnEvent { .. }
        | ServerEvent::Done { .. }
        | ServerEvent::Error { .. } => terminal::handle(
            app,
            event,
            remote,
            had_remote_resume_activity,
            usage_recovery,
        ),
        ServerEvent::SessionId { .. }
        | ServerEvent::SessionCloseRequested { .. }
        | ServerEvent::SessionRenamed { .. }
        | ServerEvent::Reloading { .. }
        | ServerEvent::ReloadProgress { .. }
        | ServerEvent::CompactedHistory { .. } => session::handle(app, event, remote),
        ServerEvent::History { .. } => history::handle(app, event, remote),
        ServerEvent::SidePaneImages { .. }
        | ServerEvent::SidePanelState { .. }
        | ServerEvent::Todos { .. }
        | ServerEvent::SwarmStatus { .. }
        | ServerEvent::SwarmPlan { .. }
        | ServerEvent::SwarmPlanProposal { .. } => collaboration::handle(app, event),
        ServerEvent::McpReady { .. }
        | ServerEvent::McpStatus { .. }
        | ServerEvent::ModelChanged { .. }
        | ServerEvent::AccountUsage { .. }
        | ServerEvent::ModelUsageUpdated { .. }
        | ServerEvent::CredentialsChanged { .. }
        | ServerEvent::SessionAccountChanged { .. }
        | ServerEvent::AvailableModelsUpdated { .. }
        | ServerEvent::ReasoningEffortChanged { .. }
        | ServerEvent::ServiceTierChanged { .. }
        | ServerEvent::TransportChanged { .. }
        | ServerEvent::CompactionModeChanged { .. } => catalog::handle(app, event),
        ServerEvent::SoftInterruptInjected { .. }
        | ServerEvent::MemoryInjected { .. }
        | ServerEvent::MemoryActivity { .. } => injections::handle(app, event),
        ServerEvent::Notification { .. } => notifications::handle(app, event),
        ServerEvent::Transcript { .. }
        | ServerEvent::VoiceActivity { .. }
        | ServerEvent::InputShellResult { .. }
        | ServerEvent::Compaction { .. }
        | ServerEvent::SplitResponse { .. }
        | ServerEvent::CompactResult { .. }
        | ServerEvent::ResumeAllResult { .. }
        | ServerEvent::AskUser { .. }
        | ServerEvent::AskUserClosed { .. }
        | ServerEvent::StdinRequest { .. }
        | ServerEvent::PeerUserMessage { .. } => actions::handle(app, event),
        _ => false,
    }
}

#[path = "server_events/activity_notice.rs"]
mod activity_notice;
use activity_notice::runtime_activity_status_notice;

#[cfg(test)]
#[path = "server_events/runtime_command_tests.rs"]
mod runtime_command_tests;
