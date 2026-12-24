// Purpose: Assemble the diagram pane and Mermaid side panel test fragments into one module.
// Invariants: Fragments share this module's namespace, so part_02 reuses TEST_FONT from fitted_image.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/diagrams.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/fitted_image.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/pane_sizing.rs
// └── crates/jcode-tui/src/tui/ui_tests/diagrams/part_02.rs
include!("diagrams/fitted_image.rs");
include!("diagrams/pane_sizing.rs");
include!("diagrams/part_02.rs");
