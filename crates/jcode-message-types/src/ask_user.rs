// Purpose: Share selectable options, questions and answers between the ask_user tool and protocol.
// Invariants: Encode multi_select as multiSelect with a false default and represent unanswered questions by an empty answer list.
// Outbound module/file tree:
// crates/jcode-message-types/src/ask_user.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/ask_user.rs
// ├── crates/jcode-app-core/src/tool/ask_user.rs
// ├── crates/jcode-app-core/src/tool/ask_user_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/protocol_tests/comm_requests.rs
// ├── crates/jcode-protocol/src/wire/events/control_events.rs
// ├── crates/jcode-protocol/src/wire/settings_requests.rs
// ├── crates/jcode-tool-core/src/lib.rs
// └── crates/jcode-tui/src/tui/app/tests/attachment_redirect/redirect_recovery.rs
//! Payload types for the `ask_user` tool, shared by the tool and the wire.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserOption {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserQuestion {
    pub question: String,
    pub header: String,
    pub options: Vec<AskUserOption>,
    #[serde(rename = "multiSelect", default)]
    pub multi_select: bool,
}

/// The user's choice for one question: option labels, or the custom text typed
/// into "Other". Empty means the question was left unanswered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserAnswer {
    pub question: String,
    pub answers: Vec<String>,
}
