// Purpose: Load platform, scroll and workspace regression cases into the key binding test namespace.
// Invariants: Keep both existing includes under the test configuration with the shared parent imports available.
// Outbound module/file tree:
// crates/jcode-tui-core/src/keybind_tests.rs
// ├── crates/jcode-tui-core/src/keybind_tests/part_01.rs
// └── crates/jcode-tui-core/src/keybind_tests/part_02.rs
include!("keybind_tests/part_01.rs");
include!("keybind_tests/part_02.rs");
