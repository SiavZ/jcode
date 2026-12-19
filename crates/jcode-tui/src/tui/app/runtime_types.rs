// Purpose: Define TUI modes, processing phases, viewport anchors, handoff results and the inert provider.
// Invariants: Replay, remote and harness providers must reject live completion and preserve their mode when forked.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/slash_command_parser.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// └── external: futures [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── ./crates/jcode-tui/src/tui/{app.rs, panel_state.rs, redraw_schedule.rs, render_state.rs, sync_wait_ratio.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{help.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{destinations.rs, queue.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_improve/{prompts.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_overnight/{schedule.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{copy_badge_state.rs, input.rs, input_helpers_01.rs, local.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_compaction_retry.rs, navigation.rs, navigation_trace.rs}
// ├── ./crates/jcode-tui/src/tui/app/{onboarding_sim.rs, remote.rs, remote_followups.rs, session_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_context_report.rs, state_ui_history_marker.rs, state_ui_messages_clear.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_compacted_history.rs, state_ui_messages_paging.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_runtime.rs, tui_lifecycle.rs, tui_lifecycle_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_history.rs, tui_lifecycle_initial_state.rs, tui_lifecycle_reload_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_remote_startup.rs, tui_lifecycle_runtime.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_session.rs, tui_lifecycle_startup.rs, tui_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_remote_identity.rs, tui_state_session.rs, tui_state_widget.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_widget_usage.rs, turn_fields.rs, usage_limit_notice.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_remote_recovery.rs, window_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/copy_selection/{mouse.rs} ./crates/jcode-tui/src/tui/app/debug_bench/{latency.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_bench/{scroll.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{cells.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{debug_swarm.rs} ./crates/jcode-tui/src/tui/app/debug_profile/{owned.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{resume.rs, session_actions.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{basic_keys.rs, queue.rs, redraw.rs, session_routing.rs, shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{submission.rs} ./crates/jcode-tui/src/tui/app/local/{background.rs}
// ├── ./crates/jcode-tui/src/tui/app/navigation/{mouse.rs, wheel.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{projects.rs} ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{input_dispatch.rs, reconnect.rs, reconnect_helpers_01.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events_event_dispatch.rs, watchdog.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{split.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{enter.rs, key_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/key_events/{shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, connect.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{errors.rs, progress.rs, runtime_command_tests.rs, stream.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{terminal.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{session.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/turn_identity_tests/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{history.rs, prepared_command.rs, reload.rs, submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_prompt_accounting.rs, credentials_changed_resend.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{idle_soft_interrupt_cancel.rs, input_image_provenance.rs, onboarding_flow.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04.rs, remote_events_reload_05.rs, scroll_copy_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/{cache_reports.rs, provider_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{session_catchup.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_image_provenance/{image_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_anchors.rs, reasoning_integrity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{interrupted_followups.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{post_connect_recovery.rs, remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{observe_tools.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{overload_replay.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{recovery_directives.rs, restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, credential_breaker.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{external_turns.rs, remote_debug_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{remote_retry_policy.rs, split_requests.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_failover_routes/{fallback_offers.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{local_submission.rs, part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{part_01.rs, reload_input_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{chat_repaint.rs, typing_scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/{edge_autoscroll.rs, selection_bottom.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{image_draw.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{reasoning_scroll.rs, scroll_momentum.rs, scroll_notches.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{transcript_overlays.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{composer_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{wheel_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{pinned_layout.rs, todo_hit_testing.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_render.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{redraw_cadence.rs} ./crates/jcode-tui/src/tui/ui_tests/{codemode_preview.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/{info_dock.rs, prepare_additional_tests.rs}
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppRuntimeMode {
    /// Normal product TUI. The client renders state owned by the jcode server.
    RemoteClient,
    /// Deterministic playback of recorded session/server events. Never calls live providers.
    Replay,
    /// Local in-process harness used by unit tests and transitional UI fixtures only.
    TestHarness,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) enum SessionPickerMode {
    #[default]
    Resume,
    CatchUp,
    /// Opt-in active sessions manager: the picker scoped to live (open)
    /// sessions, showing which are still working vs ready for input.
    ActiveSessions,
    /// First-run onboarding action picker.
    Onboarding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui) struct PendingCatchupResume {
    pub target_session_id: String,
    pub source_session_id: Option<String>,
    pub queue_position: Option<(usize, usize)>,
    pub show_brief: bool,
}

#[derive(Clone, Debug)]
pub(in crate::tui) struct RemoteResumeActivity {
    pub session_id: String,
    pub observed_at: Instant,
    pub current_tool_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui) enum PendingReloadReconnectStatus {
    AwaitingHistory { session_id: Option<String> },
}

/// Current processing status
#[derive(Clone, Default, Debug)]
pub enum ProcessingStatus {
    #[default]
    Idle,
    /// Sending request to API (with optional connection phase detail)
    Sending,
    /// Connection phase update from transport layer
    Connecting(crate::message::ConnectionPhase),
    /// Model is reasoning/thinking (real-time duration tracking)
    Thinking(Instant),
    /// Receiving streaming response
    Streaming,
    /// Waiting for network connectivity before retrying an interrupted request
    WaitingForNetwork { listener: String },
    /// Executing a tool
    RunningTool(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteStartupPhase {
    StartingServer,
    Connecting,
    LoadingSession,
    WaitingForReload,
    Reconnecting { attempt: u32 },
}

impl RemoteStartupPhase {
    pub(crate) fn header_label(&self) -> String {
        match self {
            Self::StartingServer => "starting server…".to_string(),
            Self::Connecting => "connecting to server…".to_string(),
            Self::LoadingSession => "loading session…".to_string(),
            Self::WaitingForReload => "waiting for reload…".to_string(),
            Self::Reconnecting { attempt } => format!("reconnecting ({attempt})…"),
        }
    }

    pub(crate) fn header_label_with_elapsed(&self, elapsed: Duration) -> String {
        let base = self.header_label();
        if elapsed < Duration::from_secs(1) {
            return base;
        }

        let elapsed_str = if elapsed.as_secs() < 60 {
            format!("{}s", elapsed.as_secs())
        } else {
            format!("{}m {}s", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
        };

        format!("{base} {elapsed_str}")
    }
}

pub(in crate::tui) fn reload_persisted_background_tasks_note(session_id: &str) -> String {
    crate::tool::selfdev::persisted_background_tasks_note(session_id)
}

#[derive(Clone, Default)]
pub struct CopyBadgeUiState {
    pub alt_active: bool,
    pub shift_active: bool,
    pub alt_pulse_until: Option<Instant>,
    pub shift_pulse_until: Option<Instant>,
    pub key_active: Option<(char, Instant)>,
    pub copied_feedback: Option<CopyBadgeFeedback>,
    pub expand_feedback_until: Option<Instant>,
    pub expand_feedback_line: Option<usize>,
}

#[derive(Clone)]
pub struct CopyBadgeFeedback {
    pub key: char,
    pub success: bool,
    pub expires_at: Instant,
}

/// Result from running the TUI
#[derive(Debug, Default)]
pub struct RunResult {
    /// Session ID to reload (hot-reload, no rebuild)
    pub reload_session: Option<String>,
    /// Session ID to rebuild (full git pull + cargo build + tests)
    pub rebuild_session: Option<String>,
    /// Session ID to update (download from GitHub releases and reload)
    pub update_session: Option<String>,
    /// Session ID to restart (exec into current binary, no build)
    pub restart_session: Option<String>,
    /// Idle hibernation exited the client: wait for a key, then resume this session
    pub hibernate_session: Option<String>,
    /// After `/cloud` or `/local`: exec into the session at its new location.
    pub cloud_handoff: Option<CloudHandoff>,
    /// Exit code to use (for canary wrapper communication)
    pub exit_code: Option<i32>,
    /// The session ID that was active (for resume hints on exit)
    pub session_id: Option<String>,
}

/// Where to reattach after a machine move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudHandoff {
    /// Attach to the session on a cloud host over SSH.
    Remote {
        session_id: String,
        host: String,
        working_dir: Option<String>,
    },
    /// Attach to an already cloud-owned session without submitting a continuation.
    RemoteResume {
        session_id: String,
        host: String,
        working_dir: Option<String>,
    },
    /// Resume the (returned) session locally.
    Local { session_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SendAction {
    Submit,
    Queue,
    Interleave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum ImproveMode {
    ImproveRun,
    ImprovePlan,
    RefactorRun,
    RefactorPlan,
}

impl ImproveMode {
    pub(in crate::tui) fn status_label(self) -> &'static str {
        match self {
            Self::ImproveRun => "active improvement loop",
            Self::ImprovePlan => "improvement plan-only",
            Self::RefactorRun => "active refactor loop",
            Self::RefactorPlan => "refactor plan-only",
        }
    }

    pub(in crate::tui) fn is_improve(self) -> bool {
        matches!(self, Self::ImproveRun | Self::ImprovePlan)
    }

    pub(in crate::tui) fn is_refactor(self) -> bool {
        matches!(self, Self::RefactorRun | Self::RefactorPlan)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum MouseScrollTarget {
    Chat,
    SidePane,
    HelpOverlay,
    ChangelogOverlay,
    ModelStatusOverlay,
    CommitLogOverlay,
    /// The right-hand preview pane of the /resume session picker overlay.
    SessionPickerPreview,
}

#[derive(Debug, Clone, Default)]
pub(in crate::tui) struct CompactedHistoryLazyState {
    pub total_messages: usize,
    pub visible_messages: usize,
    pub remaining_messages: usize,
    /// Number of user prompts hidden before the first visible message. Used to
    /// keep prompt numbers absolute when older history is truncated.
    pub hidden_user_prompts: usize,
    pub pending_request_visible: Option<usize>,
}

/// Pending viewport anchor used to keep the chat stable when older compacted
/// history is loaded in. Older messages are prepended above the current view,
/// which would otherwise teleport the reader to the new absolute top. We instead
/// remember the reader's distance from the bottom (which is invariant under a
/// top-side prepend) and let the next render resolve it into an absolute offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct HistoryScrollAnchor {
    /// Wrapped lines between the top of the viewport and the bottom of the
    /// transcript at the moment the load was requested. Invariant across the
    /// prepend, so `new_total - lines_from_bottom` reproduces the same view.
    pub lines_from_bottom: usize,
    /// Total wrapped line count of the frame this anchor was captured from. Used
    /// to detect when a frame with the newly-loaded content has rendered (its
    /// total differs), so the anchor can be reconciled into `scroll_offset`.
    pub base_total: usize,
}

/// Resize anchor captured against the pre-resize geometry.
///
/// The stored `scroll_offset` is a wrapped line index, which only means
/// something for the width that produced it. When a resize rewraps the
/// transcript while the reader is paused in history, the reading position is
/// captured in content coordinates instead, and the next frame resolves it
/// against the new geometry so the same message stays under the reader
/// (issue #1412, persistent half).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct PendingResizeAnchor {
    /// Where the reader was, in content coordinates. A message, or a row in a
    /// section with no message boundaries (live streaming output, retained
    /// reasoning, the header).
    pub target: jcode_tui_messages::ContentPos,
    /// Viewport width the anchor was captured at; the frame that resolves it
    /// is laid out at a different one.
    pub captured_width: u16,
    /// Resolved row the screen was showing when the anchor was captured, used
    /// to tell the stale published value from the post-resize one.
    pub captured_scroll: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct OvernightAutoPokeFingerprint {
    pub run_id: String,
    pub status: String,
    pub last_activity_at: String,
    pub events_len: usize,
    pub task_total: usize,
    pub task_completed: usize,
    pub task_active: usize,
    pub task_blocked: usize,
    pub task_validated: usize,
    pub session_message_count: usize,
    pub review_notes_mtime: Option<u64>,
    pub validation_files: usize,
}

#[derive(Debug, Clone)]
pub(in crate::tui) struct OvernightAutoPokeState {
    pub run_id: String,
    pub last_fingerprint: OvernightAutoPokeFingerprint,
    pub stalled_turns: u8,
    pub error_turns: u8,
    pub total_pokes_sent: u16,
    pub diagnostic_sent: bool,
    pub morning_report_poked: bool,
    pub final_wrap_poked: bool,
}

/// State for an in-progress OAuth/API-key login flow triggered by `/login`.
/// TUI Application state
/// See [`App::advertised_history_base`].
pub(crate) struct AdvertisedHistoryBase {
    pub(crate) session_id: String,
    pub(crate) base: crate::protocol::HistoryBase,
    pub(crate) prefix: Option<Vec<DisplayMessage>>,
    /// Images rendered with `prefix`, reused when History says
    /// `images_unchanged`.
    pub(crate) images: Option<Vec<crate::session::RenderedImage>>,
}

/// Inert provider used by runtime modes whose output is supplied by another source.
///
/// Remote clients render server events. Replay renders recorded events. Neither mode may call a
/// live provider from the TUI process.
pub(super) struct InertRuntimeProvider {
    pub(super) runtime_mode: AppRuntimeMode,
}

impl InertRuntimeProvider {
    pub(super) fn new(runtime_mode: AppRuntimeMode) -> Self {
        Self { runtime_mode }
    }

    fn provider_label(&self) -> &'static str {
        match self.runtime_mode {
            AppRuntimeMode::RemoteClient => "remote",
            AppRuntimeMode::Replay => "replay",
            AppRuntimeMode::TestHarness => "test-harness",
        }
    }
}

#[async_trait::async_trait]
impl Provider for InertRuntimeProvider {
    fn name(&self) -> &str {
        self.provider_label()
    }
    fn model(&self) -> String {
        "unknown".to_string()
    }

    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _session_id: Option<&str>,
    ) -> Result<std::pin::Pin<Box<dyn futures::Stream<Item = Result<StreamEvent>> + Send>>> {
        Err(anyhow::anyhow!(
            "{} runtime does not allow live provider completion from the TUI",
            self.provider_label()
        ))
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(InertRuntimeProvider::new(self.runtime_mode))
    }
}

pub(crate) fn extract_input_shell_command(input: &str) -> Option<&str> {
    input.trim().strip_prefix('!').map(str::trim)
}

/// Statuses whose full status line starts with the primary green circular spinner.
///
/// Keep this in sync with `ui_input::draw_status`: these statuses can be safely
/// refreshed by the one-cell spinner fast path when the status line is left aligned.
/// Network waits use a static amber retry marker, so they do not belong here.
pub(crate) fn status_uses_primary_spinner(status: &ProcessingStatus) -> bool {
    matches!(
        status,
        ProcessingStatus::Sending
            | ProcessingStatus::Connecting(_)
            | ProcessingStatus::Thinking(_)
            | ProcessingStatus::Streaming
            | ProcessingStatus::RunningTool(_)
    )
}

pub(crate) fn has_safe_slash_command_token(input: &str) -> bool {
    slash_command_parser::active_token_before_cursor(input, input.len()).is_some()
}
