// Purpose: Register the turn entry points, session operations, tool access and history helpers.
// Invariants: Keep token accounting and serverless route fixtures restricted to test builds.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/serverless_route_safety_tests.rs
// ├── crates/jcode-app-core/src/agent/session_lease_check.rs
// ├── crates/jcode-app-core/src/agent/session_memory_extraction.rs
// ├── crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/tool_unlock.rs
// ├── crates/jcode-app-core/src/agent/turn_announcements.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/local_resume.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/repl.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/session_options.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent/turn_token_usage_tests.rs
// └── crates/jcode-app-core/src/agent/turn_usage.rs
mod local_resume;
#[path = "tool_unlock.rs"]
mod tool_unlock;

use super::*;
mod entry;
mod repl;
mod session_options;
mod tool_access;
mod tool_definitions;

#[path = "session_memory_extraction.rs"]
mod session_memory_extraction;
#[path = "session_restore.rs"]
mod session_restore;

#[path = "session_lease_check.rs"]
mod session_lease_check;

#[path = "turn_history.rs"]
mod turn_history;

#[path = "turn_usage.rs"]
mod turn_usage;
#[cfg(test)]
use turn_usage::turn_token_usage_after;
#[path = "turn_announcements.rs"]
mod announcements;

#[cfg(test)]
#[path = "turn_token_usage_tests.rs"]
mod turn_token_usage_tests;

#[cfg(test)]
#[path = "serverless_route_safety_tests.rs"]
mod serverless_route_safety_tests;
