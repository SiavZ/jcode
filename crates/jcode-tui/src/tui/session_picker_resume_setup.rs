// Purpose: Create the standalone loading picker with search focus and the requested project directory.
// Invariants: Set the opening directory before applying automatic project scope.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// └── crates/jcode-tui/src/tui/session_picker/search_input.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
use super::*;

pub(super) fn standalone_resume_picker(current_dir: Option<String>) -> SessionPicker {
    let mut picker = SessionPicker::loading();
    picker.activate_search();
    picker.set_current_dir(current_dir);
    picker.apply_resume_project_scope_default();
    picker
}
