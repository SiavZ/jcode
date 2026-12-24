// Purpose: Load the ACP test modules.
// Invariants: Test names stay under cli::acp so the auth gate selects them.
// Outbound module/file tree:
// src/cli/acp/tests.rs
// ├── src/cli/acp.rs
// ├── src/cli/acp/prompt_content_tests.rs
// ├── src/cli/acp/tests/event_mapping.rs
// ├── src/cli/acp/tests/initialize.rs
// ├── src/cli/acp/tests/model_catalog.rs
// ├── src/cli/acp/tests/prompt_usage.rs
// ├── src/cli/acp/tests/session_attach.rs
// ├── src/cli/acp/tests/slash_commands.rs
// └── src/cli/acp/turn_outcome_tests.rs
use super::*;

mod event_mapping;
mod initialize;
mod model_catalog;
mod prompt_usage;
mod session_attach;
mod slash_commands;

// Prompt parsing tests live in prompt_content_tests.rs, turn usage tests in usage_tests.rs.
#[path = "prompt_content_tests.rs"]
mod prompt_content_tests;

#[path = "turn_outcome_tests.rs"]
mod turn_outcome_tests;
