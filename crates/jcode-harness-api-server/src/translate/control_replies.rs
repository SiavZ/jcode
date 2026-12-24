// Purpose: Distinguish receipt, history, completion and typed response barriers for pending controls.
// Invariants: Only credential requests carry a provider and configuration flag. Acknowledgment alone cannot complete fallible mutations.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/control_replies.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate/terminals.rs
// └── crates/jcode-harness-api-server/src/translate/tool_events.rs

//! Pending control reply contracts and terminal error correlation.

#[derive(Debug, Clone, PartialEq)]
pub(super) enum SimpleKind {
    RewindCheckpoints,
    RewindComplete,
    RuntimeCommand,
    Detach,
    Tools,
    ToolControl,
    Ping,
    History,
    /// A no_reply message completes only on context_message_added or error.
    ContextMessage,
    /// Receipt-only controls: cancel, soft interrupts, auth/usage invalidation,
    /// and the legacy background-tool fallback. Their handlers do not reject
    /// the control after ack (an idle interrupt can separately fail its turn).
    Ok,
    /// Fallible controls acknowledge receipt first, then finish with done/error.
    OkOnDone,
    /// Rewind controls finish with a replacement history rather than done.
    OkOnHistory,
    /// Awaiting `model_changed`, which carries its own error field.
    Model,
    ContextCap,
    /// Awaiting `reasoning_effort_changed`.
    ReasoningEffort,
    /// Awaiting `compacted_history`.
    Compact,
    /// Awaiting the catalog reply that answers `list_models`.
    Models,
    RuntimeInfo,
    /// Awaiting `background_tool_result`.
    BackgroundTool,
    /// Awaiting `soft_interrupts_cancelled`.
    SoftInterruptCancel,
    Credential {
        provider: String,
        configured: bool,
    },
}
