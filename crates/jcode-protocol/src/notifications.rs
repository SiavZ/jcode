// Purpose: Represent file conflicts, shared context, messages and per-session feature toggles.
// Invariants: Use kind tags for notifications and lowercase feature names. Omit missing message scope and file statistics.
// Outbound module/file tree:
// crates/jcode-protocol/src/notifications.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-app-core/src/server/comm_control.rs
// ├── crates/jcode-app-core/src/server/comm_control/dispatch.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/coordination.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/admission.rs
// ├── crates/jcode-app-core/src/server/comm_sync/plan.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm/departure.rs
// ├── crates/jcode-app-core/src/server/swarm/progress.rs
// ├── crates/jcode-app-core/src/server/swarm/restart_notice.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests/status.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_tests/departure.rs
// ├── crates/jcode-app-core/src/server/swarm_watchdog.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/protocol_tests/misc_events.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/settings_requests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/review_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// └── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
use serde::{Deserialize, Serialize};

/// Type of notification from another agent
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum NotificationType {
    /// Another agent touched a file you've worked with
    #[serde(rename = "file_conflict")]
    FileConflict {
        path: String,
        /// What the other agent did: "read", "wrote", "edited"
        operation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        /// Lines added by the edit, when the server knows them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        added: Option<u64>,
        /// Lines removed by the edit, when the server knows them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<u64>,
    },
    /// Another agent shared context
    #[serde(rename = "shared_context")]
    SharedContext { key: String, value: String },
    /// Direct message from another agent
    #[serde(rename = "message")]
    Message {
        /// Message scope: "dm", "channel", or "broadcast"
        #[serde(skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        /// Channel name for channel messages (e.g. "parser")
        #[serde(skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        /// Sender-provided one-line summary of the message. Receiving UIs
        /// render this collapsed with an expand control instead of the full
        /// body. Populated from the `tldr` field of swarm sends/reports.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tldr: Option<String>,
    },
}

/// Runtime feature names that can be toggled per session
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FeatureToggle {
    Memory,
    Swarm,
    Autoreview,
    Autojudge,
}
