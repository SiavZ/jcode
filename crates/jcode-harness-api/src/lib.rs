// Purpose: Expose versioned requests, events and client helpers and correlate flattened frames with session and request IDs.
// Invariants: Use the major version for both directions and omit reply_to on unsolicited events.
// Outbound module/file tree:
// crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-applet-types/src/lib.rs
// ├── crates/jcode-harness-api/src/client.rs
// ├── crates/jcode-harness-api/src/edit_stats.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/events/payloads.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/capability_coverage.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/schema_snapshot.rs
// ├── crates/jcode-harness-api/src/inline_html.rs
// ├── crates/jcode-harness-api/src/requests.rs
// ├── crates/jcode-harness-api/src/runtime_commands.rs
// ├── crates/jcode-harness-api/src/sockets.rs
// ├── crates/jcode-harness-api/src/swarm_metadata.rs
// ├── crates/jcode-harness-api/src/transcript.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-side-panel-types/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-app-core/src/server/mobile_local_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_commands.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/tests.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/edit_stats.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/stdio_tests.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate/creation_policy.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate/session_files.rs
// ├── crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_recovery_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/activity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/context_cap.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/history_panels.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/messages.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/request_routing.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/retention.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/rewind_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/text_framing_tests/citations.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/tool_controls.rs
// ├── crates/jcode-harness-api-server/src/translate_tests_additional_tests.rs
// ├── crates/jcode-harness-api-server/src/user_response_capability_tests.rs
// ├── crates/jcode-harness-api/examples/harness_repl.rs
// ├── crates/jcode-harness-api/src/client.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/schema_snapshot.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/session_frames.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/soft_interrupt_frames.rs
// ├── crates/jcode-sdk/examples/ssh_prompt.rs
// ├── crates/jcode-sdk/src/auth.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/client/controls.rs
// ├── crates/jcode-sdk/src/client/event_stream.rs
// ├── crates/jcode-sdk/src/client/events.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// ├── crates/jcode-sdk/src/client/reader.rs
// ├── crates/jcode-sdk/src/client/rewind.rs
// ├── crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/client/session_tools.rs
// ├── crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-sdk/src/client/turn.rs
// ├── crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/launch/shared.rs
// ├── crates/jcode-sdk/src/launch_upgrade.rs
// ├── crates/jcode-sdk/src/launch_upgrade_tests.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/src/native_ssh/tests.rs
// ├── crates/jcode-sdk/src/sdk_tests/turn_retry.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// ├── crates/jcode-sdk/src/turn_retry.rs
// ├── crates/jcode-sdk/tests/client_behavior.rs
// ├── crates/jcode-sdk/tests/client_behavior/additional_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/event_routing.rs
// ├── crates/jcode-sdk/tests/client_behavior/protocol_disconnect.rs
// ├── crates/jcode-sdk/tests/client_behavior/protocol_partial_disconnect.rs
// ├── crates/jcode-sdk/tests/client_behavior/rewind_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/runtime_and_files.rs
// ├── crates/jcode-sdk/tests/client_behavior/session_options.rs
// ├── crates/jcode-sdk/tests/client_behavior/soft_interrupt_tests.rs
// ├── crates/jcode-sdk/tests/client_behavior/terminal_outcome.rs
// ├── crates/jcode-sdk/tests/client_behavior/tools.rs
// ├── crates/jcode-sdk/tests/client_behavior/turns.rs
// ├── crates/jcode-sdk/tests/context_cap.rs
// ├── crates/jcode-sdk/tests/lifecycle_events.rs
// ├── crates/jcode-sdk/tests/structured_output.rs
// ├── crates/jcode-sdk/tests/user_response_capability.rs
// └── sdk/typescript/test/schema-parity.test.ts
//! Stable, versioned client API for the jcode harness (agent runtime).
//!
//! This crate defines the *public* boundary between the harness and any UI
//! (TUI, desktop, web, scripts). It is deliberately smaller than the internal
//! `jcode-protocol`: only curated, stable surface lives here.
//!
//! Design rules (see docs/HARNESS_API_AND_DESKTOP_REWRITE.md):
//! - Every frame is one JSON object on one line (NDJSON).
//! - Every frame carries `v`, the protocol major version.
//! - Clients must ignore unknown fields and skip unknown event kinds
//!   (both enums carry an `Unknown` catch-all via `#[serde(other)]`-style
//!   fallback on deserialization).
//! - Additive changes bump `API_VERSION_MINOR`; breaking changes bump
//!   `API_VERSION_MAJOR` and must be negotiated in the handshake.
#![deny(unsafe_code)]

use serde::{Deserialize, Serialize};

mod client;
mod edit_stats;
mod events;
pub mod inline_html;
pub use edit_stats::{
    enrich_sessions_from_edit_stats, enrich_sessions_from_local_edit_stats, record_session_edit,
};
mod requests;
mod runtime_commands;
pub use runtime_commands::{RuntimeCommand, RuntimeCommandOutput};
mod sockets;
mod swarm_metadata;
pub mod transcript;

pub use client::{FrameError, HarnessClient, read_frame, write_frame};
pub use events::*;
pub use jcode_applet_types;
pub use jcode_session_types::{
    RewindCheckpoint, RewindMode, RewindResult, RewindTargetKind, TurnStopReason,
};
pub use jcode_side_panel_types::{
    SidePanelPage, SidePanelPageFormat, SidePanelPageSource, SidePanelSnapshot,
};
pub use jcode_usage_types::{ModelUsage, compare_model_usage};
pub use requests::*;
pub use sockets::{api_socket_path, legacy_socket_path, runtime_dir};
pub use swarm_metadata::{
    enrich_sessions_from_local_swarm_state, enrich_sessions_from_swarm_state,
};

#[cfg(test)]
#[path = "harness_api_tests/schema_snapshot.rs"]
mod schema_snapshot_tests;

#[cfg(test)]
#[path = "harness_api_tests/capability_coverage.rs"]
mod capability_coverage_tests;

/// Protocol major version. Breaking changes only.
pub const API_VERSION_MAJOR: u32 = 1;
/// Protocol minor version. Additive changes.
pub const API_VERSION_MINOR: u32 = 17;

/// Envelope wrapping every client-to-server frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClientFrame {
    /// Protocol major version.
    pub v: u32,
    /// Client-chosen id echoed in acks/replies. Monotonic per connection.
    pub id: u64,
    #[serde(flatten)]
    pub request: ApiRequest,
}

/// Envelope wrapping every server-to-client frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerFrame {
    /// Protocol major version.
    pub v: u32,
    /// The request id this frame replies to, if any. Streaming events that
    /// are not direct replies omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
    #[serde(flatten)]
    pub event: ApiEvent,
}

impl ClientFrame {
    pub fn new(id: u64, request: ApiRequest) -> Self {
        Self {
            v: API_VERSION_MAJOR,
            id,
            request,
        }
    }
}

impl ServerFrame {
    pub fn event(event: ApiEvent) -> Self {
        Self {
            v: API_VERSION_MAJOR,
            reply_to: None,
            event,
        }
    }

    pub fn reply(reply_to: u64, event: ApiEvent) -> Self {
        Self {
            v: API_VERSION_MAJOR,
            reply_to: Some(reply_to),
            event,
        }
    }
}

impl ApiEvent {
    /// The session that owns this event, if it names one.
    pub fn session_id(&self) -> Option<&str> {
        use ApiEvent::*;
        match self {
            RuntimeCommandResult { session_id, .. }
            | AppletState { session_id, .. }
            | SidePaneImages { session_id, .. }
            | WakeRequested { session_id, .. }
            | FileContent { session_id, .. }
            | Files { session_id, .. }
            | TextMatches { session_id, .. }
            | FileStatus { session_id, .. }
            | TodoState { session_id, .. }
            | TextDelta { session_id, .. }
            | TextDone { session_id, .. }
            | TextReplace { session_id, .. }
            | ReasoningDelta { session_id, .. }
            | ReasoningDone { session_id, .. }
            | McpReady { session_id, .. }
            | ToolOutputDelta { session_id, .. }
            | ToolStart { session_id, .. }
            | ToolInputDelta { session_id, .. }
            | ToolExec { session_id, .. }
            | ToolDone { session_id, .. }
            | ToolCall { session_id, .. }
            | Tools { session_id, .. }
            | SidePanelState { session_id, .. }
            | TokenUsage { session_id, .. }
            | ContextCapChanged { session_id, .. }
            | KvCacheMiss { session_id, .. }
            | TurnDone { session_id, .. }
            | SoftInterruptInjected { session_id, .. }
            | TurnStopped { session_id, .. }
            | BackgroundProgress { session_id, .. }
            | MessageAccepted { session_id, .. }
            | PeerUserMessage { session_id, .. }
            | PermissionRequest { session_id, .. }
            | SessionStatus { session_id, .. }
            | SessionRecovery { session_id, .. }
            | ModelInfo { session_id, .. }
            | RuntimeInfo { session_id, .. }
            | ConnectionPhase { session_id, .. }
            | Models { session_id, .. }
            | Compacted { session_id, .. }
            | SessionRenamed { session_id, .. }
            | RewindCheckpoints { session_id, .. }
            | RewindComplete { session_id, .. }
            | ConversationReplaced { session_id, .. }
            | History { session_id, .. } => Some(session_id.as_str()),
            Attached { session } | SessionForked { session } => Some(session.session_id.as_str()),
            HelloOk { .. }
            | Ok
            | Error { .. }
            | Sessions { .. }
            | Pong
            | SoftInterruptsCancelled { .. }
            | BackgroundToolResult { .. }
            | CredentialUpdated { .. }
            | Unknown => None,
        }
    }
}
