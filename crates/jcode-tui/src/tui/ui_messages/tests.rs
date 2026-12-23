// Purpose: Declare the message renderer tests and their shared text helpers.
// Invariants: Serialize tests that change the glyph environment.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/ui_messages/assistant_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/edit_tool_diff_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/failure_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/gmail_drafts_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/provider_card_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled_run_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_notice_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_row_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests_helpers_01_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests_tool_output_visibility.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_assessment_update_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_dependency_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_outcome_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_tool_output_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_card_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_failure_row_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_render_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_row_tests.rs
// └── crates/jcode-tui/src/tui/ui_messages/usage_card_tests.rs
use super::*;

#[path = "assistant_message_tests.rs"]
mod assistant_message_tests;
#[path = "background_task_tests.rs"]
mod background_task_tests;
#[path = "edit_tool_diff_tests.rs"]
mod edit_tool_diff_tests;
#[path = "inline_diff_tests.rs"]
mod inline_diff_tests;
#[path = "scheduled_run_tests.rs"]
mod scheduled_run_tests;
#[path = "swarm_message_tests.rs"]
mod swarm_message_tests;
#[path = "system_message_tests.rs"]
mod system_message_tests;
#[path = "system_row_tests.rs"]
mod system_row_tests;
#[path = "todo_assessment_update_tests.rs"]
mod todo_assessment_update_tests;
#[path = "todo_card_tests.rs"]
mod todo_card_tests;
#[path = "todo_dependency_tests.rs"]
mod todo_dependency_tests;
#[path = "todo_outcome_tests.rs"]
mod todo_outcome_tests;
#[path = "todo_tool_output_tests.rs"]
mod todo_tool_output_tests;
#[path = "tool_card_tests.rs"]
mod tool_card_tests;
#[path = "tool_failure_row_tests.rs"]
mod tool_failure_row_tests;
#[path = "tool_row_tests.rs"]
mod tool_row_tests;
#[path = "usage_card_tests.rs"]
mod usage_card_tests;

fn extract_line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
}

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn leading_spaces(text: &str) -> usize {
    text.chars().take_while(|c| *c == ' ').count()
}

/// Glyph choice reads `TERM`/`TERM_PROGRAM`, so tests that set them or assert
/// on the chosen glyphs share the crate-wide env lock, not a private one.
fn system_glyph_env_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

#[path = "failure_tests.rs"]
mod failures;

include!("gmail_drafts_tests.rs");

#[path = "tool_render_tests.rs"]
mod tool_render;

#[path = "provider_card_tests.rs"]
mod provider_card_tests;

#[path = "tests_additional_tests.rs"]
mod additional_pinned_dependency_label_uses_available_width_and_palette;

#[path = "tests_tool_output_visibility.rs"]
mod tool_output_visibility;

include!("tests_helpers_01_tests.rs");

#[path = "system_notice_tests.rs"]
mod system_notices;
