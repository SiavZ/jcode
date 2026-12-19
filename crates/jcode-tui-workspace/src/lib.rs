//! Purpose: Expose workspace navigation and rendering with the shared TUI color helpers.
//! Invariants: Keep the color_support module path backed by jcode_tui_style.
//! Outbound module/file tree:
//! crates/jcode-tui-workspace/src/lib.rs
//! ├── crates/jcode-tui-style/src/color.rs
//! ├── crates/jcode-tui-workspace/src/workspace_map.rs
//! └── crates/jcode-tui-workspace/src/workspace_map_widget.rs
//! Inbound consuming file tree:
//! crates/jcode-tui-workspace/src/lib.rs
//! ├── crates/jcode-tui-markdown/src/lib.rs
//! ├── crates/jcode-tui-markdown/src/markdown_wrap.rs
//! ├── crates/jcode-tui-mermaid/src/lib.rs
//! ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
//! ├── crates/jcode-tui-mermaid/src/widget_draw.rs
//! └── crates/jcode-tui-mermaid/src/widget_fit.rs
#![deny(unsafe_code)]
pub use jcode_tui_style::color as color_support;
pub mod workspace_map;
pub mod workspace_map_widget;
