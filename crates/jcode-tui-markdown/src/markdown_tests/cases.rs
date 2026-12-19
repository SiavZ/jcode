// Purpose: Register the renderer regression groups under the shared Markdown fixtures.
// Invariants: Keep all case groups test-only and retain the shared fixture scope.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_tests/cases.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/list_spacing.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/placeholders.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering_reasoning_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/streaming_cache.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/structured_alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/wrapping_currency.rs
// └── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
use super::*;

include!("cases/rendering.rs");
include!("cases/latex_streaming.rs");
include!("cases/streaming_cache.rs");
include!("cases/wrapping_currency.rs");
#[cfg(feature = "mermaid-renderer")]
include!("cases/placeholders.rs");

mod list_spacing;
mod rendering_reasoning_tests;
mod structured_alignment;
mod tables_and_diagrams;
