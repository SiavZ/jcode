// Purpose: Assemble the diagram pane and Mermaid side panel test fragments into one module.
// Invariants: Fragments share this module's namespace, so part_02 reuses constants defined in part_01.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/diagrams.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/part_01.rs
// └── crates/jcode-tui/src/tui/ui_tests/diagrams/part_02.rs
include!("diagrams/part_01.rs");
include!("diagrams/part_02.rs");
