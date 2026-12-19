// Purpose: Expose parsing, math layout, reasoning markup and wrapping through a backend-neutral document API.
// Invariants: Keep terminal styling and pixel measurement in adapters and forbid unsafe code.
// Outbound module/file tree:
// crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-render-core/src/markdown.rs
// ├── crates/jcode-render-core/src/math.rs
// ├── crates/jcode-render-core/src/model.rs
// ├── crates/jcode-render-core/src/preprocess.rs
// ├── crates/jcode-render-core/src/reasoning.rs
// ├── crates/jcode-render-core/src/tests.rs
// └── crates/jcode-render-core/src/wrap.rs
// Inbound consuming file tree:
// crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-base/src/session/render/history.rs
// ├── crates/jcode-base/src/session_tests/reasoning_render_tests.rs
// ├── crates/jcode-render-core/src/tests.rs
// ├── crates/jcode-render-core/tests/latex_robustness.rs
// ├── crates/jcode-render-core/tests/latex_robustness/markdown.rs
// └── crates/jcode-render-core/tests/latex_streaming_regressions.rs
//! # jcode-render-core
//!
//! Backend-neutral document/render model shared by jcode's front-ends (the
//! ratatui TUI and the desktop GPU UI).
//!
//! The pipeline is split at the seam where backends actually differ:
//!
//! ```text
//!   text ─▶ parse_markdown ─▶ Document (neutral blocks/spans) ─▶ wrap ─▶ adapter ─▶ backend draw
//! ```
//!
//! Everything up to and including wrapping is shared here. Each front-end owns
//! only a thin adapter: it resolves [`model::StyleRole`] to concrete colors and
//! turns [`model::StyledLine`]s into its own draw primitives (`ratatui::Line`
//! for the TUI, glyph runs for the desktop), and supplies a
//! [`wrap::WidthMeasure`] for its width units.
//!
//! This model is extracted from the *working* TUI markdown renderer
//! (`jcode-tui-markdown`); that renderer remains authoritative until this core
//! reaches parity, after which front-ends migrate onto it.
#![deny(unsafe_code)]

pub mod markdown;
pub mod math;
pub mod model;
pub mod preprocess;
pub mod reasoning;
pub mod wrap;

pub use markdown::{MarkdownParseOptions, parse_markdown, parse_markdown_with_options};
pub use math::{render_display_latex, render_inline_latex};
pub use model::{
    Alignment, Block, BlockKind, Document, FillRole, StyleRole, StyledLine, StyledSpan, TextAttrs,
};
pub use preprocess::{escape_currency_dollars, normalize_latex_math};
pub use reasoning::{
    REASONING_SENTINEL, reasoning_line_content, reasoning_line_markup, reasoning_partial_markup,
    reasoning_summary_line_markup,
};
pub use wrap::{ColumnWidth, WidthMeasure, wrap_line, wrap_lines};

#[cfg(test)]
mod tests;
