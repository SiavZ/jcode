// Purpose: Describe tool, session, UI, authentication and swarm notifications and re-export maintenance statuses.
// Invariants: Retain session scope and reuse shared batch and background payload types.
// Outbound module/file tree:
// crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-background-types/src/lib.rs
// ├── crates/jcode-base/src/bus/payloads/maintenance.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_dependencies.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_recovery_spam.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_resume_expired.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_upgrade_background.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests/admission.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/fanout.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_stale_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_antigravity_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_login_exchange.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/clipboard_paste_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/inline_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/shell_commands.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/local/background_delivery_tests.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/login_completion.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance_cards.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// └── crates/jcode-tui/src/tui/app/turn/execute.rs
use crate::message::ToolCall;
use crate::side_panel::SidePanelSnapshot;
use crate::todo::TodoItem;
pub use jcode_background_types::{
    BackgroundTaskCompleted, BackgroundTaskProgress, BackgroundTaskProgressEvent,
    BackgroundTaskProgressKind, BackgroundTaskProgressSource, BackgroundTaskStalled,
    BackgroundTaskStatus,
};
pub use jcode_batch_types::{BatchProgress, BatchSubcallProgress, BatchSubcallState};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod maintenance;
pub use maintenance::{ClientMaintenanceAction, SessionUpdateStatus, UpdateStatus};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToolStatus {
    Running,
    Completed,
    Error,
}

impl ToolStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolStatus::Running => "running",
            ToolStatus::Completed => "completed",
            ToolStatus::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolEvent {
    pub session_id: String,
    pub message_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub status: ToolStatus,
    /// Agent-provided human-readable intent for this tool call.
    pub intent: Option<String>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TodoEvent {
    pub session_id: String,
    pub todos: Vec<TodoItem>,
}

#[derive(Clone, Debug)]
pub struct LaneEdited {
    pub coordinator: String,
    pub worker: String,
    pub lane: String,
    pub summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolSummaryState {
    pub status: String,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolSummary {
    pub id: String,
    pub tool: String,
    pub state: ToolSummaryState,
}

/// Status update from a subagent (used by Task tool)
#[derive(Clone, Debug)]
pub struct SubagentStatus {
    pub session_id: String,
    pub status: String, // e.g., "calling API", "running grep", "streaming"
    pub model: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ManualToolCompleted {
    pub session_id: String,
    pub tool_call: ToolCall,
    pub output: String,
    pub is_error: bool,
    pub title: Option<String>,
    pub duration_ms: u64,
}

/// Type of file operation for swarm awareness
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum FileOp {
    Read,
    Write,
    Edit,
}

impl FileOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileOp::Read => "read",
            FileOp::Write => "wrote",
            FileOp::Edit => "edited",
        }
    }

    pub fn is_modification(&self) -> bool {
        matches!(self, FileOp::Write | FileOp::Edit)
    }
}

/// File touch event for swarm coordination
#[derive(Clone, Debug)]
pub struct FileTouch {
    pub session_id: String,
    pub path: PathBuf,
    pub op: FileOp,
    /// Agent-provided intent for the tool call that touched this file.
    pub intent: Option<String>,
    /// Human-readable summary like "edited lines 45-60" or "read 200 lines"
    pub summary: Option<String>,
    /// Optional compact preview of what changed. Keep this short and already truncated.
    pub detail: Option<String>,
    /// Lines added by this touch (0 for reads).
    pub added: u64,
    /// Lines removed by this touch (0 for reads).
    pub removed: u64,
}

/// Streaming output tail for a swarm worker session, used to render the inline
/// swarm gallery's live viewports. The text is a short, already-truncated tail
/// of the worker's in-progress assistant output (not the full transcript).
#[derive(Clone, Debug)]
pub struct SwarmOutputTail {
    /// Session id of the worker producing output.
    pub session_id: String,
    /// Recent output tail (capped to a handful of lines by the producer).
    pub tail: String,
}

#[derive(Clone, Debug)]
pub struct LoginCompleted {
    pub provider: String,
    pub success: bool,
    pub message: String,
}

/// A saved-login replacement belongs to one window and one OAuth attempt.
#[derive(Clone, Debug)]
pub struct SavedAccountLoginCompleted {
    pub origin_session_id: String,
    pub request_id: String,
    pub label: String,
    pub old_identity: Option<String>,
    pub new_identity: Option<String>,
    pub replace: bool,
    pub commit_claimed: bool,
    pub exchange_claimed: bool,
    /// 0 = waiting, 1 = persistence claimed, 2 = cancelled, 3 = failed,
    /// 4 = token exchange in progress. Shared by both
    /// completion paths so manual paste and loopback can never both commit.
    pub attempt: std::sync::Arc<std::sync::atomic::AtomicU8>,
    pub login: LoginCompleted,
}

/// Result of the first-run onboarding default-model validation ping. Published
/// after the new-session screen runs a lightweight live check of the
/// auto-selected default model so the UI can show a single "ready"/"failed"
/// validation line instead of the usual login/import chatter.
#[derive(Clone, Debug)]
pub struct OnboardingModelValidated {
    /// Session the validation was started for; the UI ignores stale results.
    pub session_id: String,
    /// Friendly model label shown to the user (e.g. "GPT-5.5 (low)").
    pub model_label: String,
    /// Provider key backing the default model (e.g. "anthropic", "openai") so
    /// the readiness summary can avoid listing the default provider twice.
    pub provider_key: Option<String>,
    /// Whether the live validation ping succeeded.
    pub ok: bool,
    /// Optional short detail (failure reason) shown after a failed check.
    pub detail: Option<String>,
}

#[derive(Clone, Debug)]
pub struct InputShellCompleted {
    pub session_id: String,
    pub result: crate::message::InputShellResult,
}

#[derive(Clone, Debug)]
pub enum ClipboardPasteKind {
    Smart,
    ImageOnly,
    ImageUrl { fallback_text: Option<String> },
}

#[derive(Clone, Debug)]
pub enum ClipboardPasteContent {
    Text(String),
    Image {
        media_type: String,
        base64_data: String,
    },
    Empty,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct ClipboardPasteCompleted {
    pub session_id: String,
    pub kind: ClipboardPasteKind,
    pub content: ClipboardPasteContent,
}

#[derive(Clone, Debug)]
pub struct ModelRefreshCompleted {
    pub session_id: String,
    pub result: std::result::Result<jcode_provider_core::ModelCatalogRefreshSummary, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiActivityKind {
    Auth,
    Catalog,
    Background,
}

impl UiActivityKind {
    pub fn scope(&self) -> &'static str {
        match self {
            Self::Auth => "auth_activity",
            Self::Catalog => "catalog_activity",
            Self::Background => "background_activity",
        }
    }
}

#[derive(Clone, Debug)]
pub struct UiActivity {
    pub session_id: Option<String>,
    pub kind: UiActivityKind,
    pub message: String,
    pub status_notice: Option<String>,
}

impl UiActivity {
    pub fn new(
        session_id: Option<String>,
        kind: UiActivityKind,
        message: impl Into<String>,
        status_notice: Option<impl Into<String>>,
    ) -> Self {
        Self {
            session_id,
            kind,
            message: message.into(),
            status_notice: status_notice.map(Into::into),
        }
    }

    pub fn auth(
        session_id: Option<String>,
        message: impl Into<String>,
        status_notice: Option<impl Into<String>>,
    ) -> Self {
        Self::new(session_id, UiActivityKind::Auth, message, status_notice)
    }

    pub fn catalog(
        session_id: Option<String>,
        message: impl Into<String>,
        status_notice: Option<impl Into<String>>,
    ) -> Self {
        Self::new(session_id, UiActivityKind::Catalog, message, status_notice)
    }

    pub fn background(
        session_id: Option<String>,
        message: impl Into<String>,
        status_notice: Option<impl Into<String>>,
    ) -> Self {
        Self::new(
            session_id,
            UiActivityKind::Background,
            message,
            status_notice,
        )
    }

    pub fn is_visible_to_session(&self, session_id: &str) -> bool {
        match self.session_id.as_deref() {
            Some(target) => target == session_id,
            None => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct GitStatusCompleted {
    pub session_id: String,
    pub result: std::result::Result<String, String>,
}

/// A backgrounded `swarm await_members` watcher reached a terminal result
/// (members satisfied the target status, or the wait timed out).
///
/// Carries the already-rendered notification/wake payloads so the server's bus
/// monitor can deliver completion through the same notify/wake path as
/// background tasks, without re-coupling `jcode-base` to swarm internals.
#[derive(Clone, Debug)]
pub struct SwarmAwaitCompleted {
    /// Session that requested the await (delivery target).
    pub session_id: String,
    /// Whether the await completed successfully (false = timed out).
    pub completed: bool,
    /// Human-readable summary line (e.g. "All 2 members are done: fox, wolf").
    pub summary: String,
    /// Rich, already-formatted notification body (member statuses + reports).
    pub notification: String,
    /// Surface a notification card to attached clients.
    pub notify: bool,
    /// Wake an idle requesting agent (or soft-interrupt it when busy).
    pub wake: bool,
}

/// A worker report that must reach its owner's model, not just its UI.
#[derive(Clone, Debug)]
pub struct SwarmWorkerReported {
    pub session_id: String,
    pub worker_session_id: String,
    pub notification: String,
}

/// A message pushed by an MCP channel server (`notifications/claude/channel`,
/// e.g. claude-peers) to the session that owns that server.
#[derive(Clone, Debug)]
pub struct PeerMessageReceived {
    pub session_id: String,
    pub notification: String,
}

/// A provider that runs its own agent loop (Claude Code) started a turn by
/// itself while no jcode turn was listening, e.g. after one of its background
/// tasks finished. The session needs a turn to show and serve that work.
#[derive(Clone, Debug)]
pub struct ProviderTurnStarted {
    pub session_id: String,
    pub message: String,
}

/// Result of a `/productivity` report generation run.
///
/// Carries already-rendered outputs (markdown + PNG bytes) so the TUI layer can
/// display/copy them without depending on the productivity crate's types here in
/// `jcode-base`.
#[derive(Clone, Debug)]
pub struct ProductivityReportReady {
    pub session_id: String,
    pub result: std::result::Result<ProductivityReportPayload, String>,
}

#[derive(Clone, Debug)]
pub struct ProductivityReportPayload {
    /// Rendered Markdown report for the transcript.
    pub markdown: String,
    /// PNG dashboard bytes.
    pub png: Vec<u8>,
    /// Filesystem path the PNG was saved to.
    pub png_path: std::path::PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SidePanelUpdated {
    pub session_id: String,
    pub snapshot: SidePanelSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppletsUpdated {
    pub session_id: String,
    pub snapshot: jcode_applet_types::AgentApplets,
}
