// Purpose: Assemble live response handlers and convert attempt counters into client usage events.
// Invariants: Preserve response-only status, pricing, cache lifetimes and effective input budget.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-app-core/src/agent/relayed_round_tests.rs
// ├── crates/jcode-app-core/src/agent/response_recovery.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/streaming/usage.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/display.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/events.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/response.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_tests.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-base/src/protocol.rs
// └── crates/jcode-message-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/relayed_round_tests.rs
// ├── crates/jcode-app-core/src/agent/stream_request_preparation.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/display.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/events.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/response.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/tool_round.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc_tests.rs
use super::messages::AttemptUsage;
use super::response_recovery::MalformedToolCallInfo;
use super::*;

use super::streaming::{
    ContinuationCounts, EventAction, StreamOutcome, StreamRound, StreamUsageRecorder, ToolReceipts,
    wait_for_provider,
};
mod events;
mod receive;
mod response;
mod tool_round;

mod display;
mod driver;
use display::LiveStream;
#[path = "turn_streaming_mpsc_helpers.rs"]
mod helpers;
use crate::stream_batching::BatchingSender;
pub use helpers::take_relayed_round;
use helpers::{RequestRoute, cache_system_signature};
use turn_network_recovery_mpsc::send_turn_event;

pub use super::tools::JCODE_NATIVE_TOOLS;

#[path = "tool_handoff.rs"]
mod tool_handoff;
use tool_handoff::{
    auto_background_allowed, incomplete_turn_stop, reload_interrupted_tool_result,
    wait_for_tool_handoff,
};
pub(super) use tool_handoff::{execute_with_background, has_user_prompt};
#[path = "stream_request_preparation.rs"]
mod stream_request_preparation;

pub(super) use turn_network_recovery_mpsc::NetworkRecoveryAction;
#[path = "turn_network_recovery_mpsc.rs"]
mod turn_network_recovery_mpsc;

impl AttemptUsage {
    fn live_event(
        &self,
        budget: usize,
        cache_write_ttls: Option<jcode_message_types::CacheWriteTtls>,
    ) -> ServerEvent {
        let [input, output, cache_read_input, cache_creation_input] = self.counters();
        ServerEvent::TokenUsage {
            input: input.unwrap_or(0),
            output: output.unwrap_or(0),
            response_only: self.mirror,
            prompt_tokens: self.prompt_tokens,
            cache_read_input,
            cache_creation_input,
            cache_write_ttls,
            effective_budget: Some(budget),
            pricing: self.pricing(),
        }
    }
}

#[cfg(test)]
#[path = "turn_streaming_mpsc_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "relayed_round_tests.rs"]
mod relayed_round_tests;
