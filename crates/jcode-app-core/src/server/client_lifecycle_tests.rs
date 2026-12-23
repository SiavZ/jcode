//! Purpose: Compose isolated connection, session recovery and wire acceptance fixtures.
//! Invariants: New metadata fixtures install isolated storage and test-session mode; socket handlers finish or abort before their environment guards restore state.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! ├── crates/jcode-app-core/src/server.rs
//! ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_01_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_02_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_03_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_04_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_part_05_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_task.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/control_requests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_services.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/stream_coalescing.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests_additional_tests.rs
//! ├── crates/jcode-app-core/src/server/client_response_capability_tests.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/turn_cancel_registry.rs
//! ├── crates/jcode-base/src/auth/mod.rs
//! ├── crates/jcode-base/src/bus.rs
//! ├── crates/jcode-base/src/env.rs
//! ├── crates/jcode-base/src/mcp/mod.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-base/src/session.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! ├── crates/jcode-message-types/src/lib.rs
//! ├── crates/jcode-protocol/src/lib.rs
//! ├── external: anyhow [test]
//! ├── external: async_trait [test]
//! ├── external: futures [test]
//! ├── external: serde_json [test]
//! ├── external: std [test]
//! ├── external: tempfile [test]
//! └── external: tokio [test]
//! Inbound consuming file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_tests.rs
//! ├── crates/jcode-app-core/src/server/checkpoint_tool_tests.rs
//! ├── crates/jcode-app-core/src/server/client_checkpoint_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_daemon_continuation_socket_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_socket_tests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_profile_sources.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/agent_task.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/continuations.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/control_requests.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/interrupt_failures.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/mcp_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/profile_validation.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/provisional_session.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/reattach.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/runtime_usage.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/sdk_callbacks.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_services.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/stream_coalescing.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests/system_prompt.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_tests_additional_tests.rs
//! └── crates/jcode-app-core/src/server/client_lifecycle_wake_tests.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]
include!("client_lifecycle_part_01_tests.rs");
include!("client_lifecycle_part_02_tests.rs");
include!("client_lifecycle_part_03_tests.rs");
include!("client_lifecycle_part_04_tests.rs");
include!("client_lifecycle_part_05_tests.rs");
