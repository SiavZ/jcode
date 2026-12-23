// Purpose: Define the captured turn result and assemble the blocking response and tool handlers.
// Invariants: Return interruption separately from captured text and keep retry fixtures test-only.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/provider_prewarm.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/retry_rollback_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-app-core/src/agent/turn_loop_policy.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_loops_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
// └── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_loops.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/provider_prewarm.rs
// ├── crates/jcode-app-core/src/agent/retry_rollback_usage_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loop_policy.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/events.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/response.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_loops_tests.rs
// └── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
use super::messages::AttemptUsage;
use super::response_recovery::MalformedToolCallInfo;
use super::streaming::{
    ContinuationCounts, EventAction, StreamOutcome, StreamRound, StreamUsageRecorder, ToolReceipts,
    wait_for_provider,
};
use super::turn_streaming_mpsc::NetworkRecoveryAction;
use super::*;
mod driver;
mod events;
mod receive;
mod response;
mod tool_round;

#[path = "provider_prewarm.rs"]
mod provider_prewarm;

#[path = "turn_loop_policy.rs"]
mod turn_loop_policy;

#[path = "turn_network_recovery_blocking.rs"]
mod turn_network_recovery_blocking;

pub(crate) struct CapturedTurn {
    pub(crate) text: String,
    pub(crate) interrupted: bool,
}

#[cfg(test)]
#[path = "turn_loops_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "retry_rollback_usage_tests.rs"]
mod retry_rollback_usage_tests;
