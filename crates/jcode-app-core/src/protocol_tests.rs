// Purpose: Collect request and event decoding fixtures from before the protocol crate split.
// Invariants: Preserve the original JSON decoders and keep the detached suite outside the application build.
// Outbound module/file tree:
// crates/jcode-app-core/src/protocol_tests.rs
// ├── crates/jcode-app-core/src/protocol_tests/comm_requests.rs
// ├── crates/jcode-app-core/src/protocol_tests/comm_responses.rs
// ├── crates/jcode-app-core/src/protocol_tests/core_events.rs
// ├── crates/jcode-app-core/src/protocol_tests/misc_events.rs
// ├── crates/jcode-app-core/src/protocol_tests/randomized.rs
// ├── crates/jcode-app-core/src/protocol_tests/task_requests.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [test]
// └── external: serde_json [test]
use super::*;
use anyhow::{Result, anyhow};

fn parse_request_json(json: &str) -> Result<Request> {
    serde_json::from_str(json).map_err(Into::into)
}

fn parse_event_json(json: &str) -> Result<ServerEvent> {
    serde_json::from_str(json).map_err(Into::into)
}

include!("protocol_tests/core_events.rs");
include!("protocol_tests/comm_requests.rs");
include!("protocol_tests/comm_responses.rs");
include!("protocol_tests/misc_events.rs");
include!("protocol_tests/randomized.rs");

#[path = "protocol_tests/task_requests.rs"]
mod task_requests;
