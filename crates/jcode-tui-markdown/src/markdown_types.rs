// Purpose: Define Markdown display modes and line-indexed copy targets.
// Invariants: Keep default modes and user-visible copy notices consistent across callers.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_types.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/list_spacing.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/streaming_cache.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection/tests.rs
// ├── crates/jcode-tui/src/tui/ui_memory_estimates/payload_sizes.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// └── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
pub enum DiagramDisplayMode {
    #[default]
    None,
    Margin,
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
pub enum MarkdownSpacingMode {
    #[default]
    Compact,
    Document,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LatexRenderingMode {
    None,
    Unicode,
    #[default]
    Image,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyTargetKind {
    CodeBlock { language: Option<String> },
    Blockquote,
    Math { display: bool },
    Error,
    ToolOutput,
}

impl CopyTargetKind {
    pub fn label(&self) -> String {
        match self {
            Self::CodeBlock { language } => language
                .as_deref()
                .filter(|lang| !lang.is_empty())
                .unwrap_or("code")
                .to_string(),
            Self::Blockquote => "quote".to_string(),
            Self::Math { .. } => "math".to_string(),
            Self::Error => "error".to_string(),
            Self::ToolOutput => "output".to_string(),
        }
    }

    pub fn copied_notice(&self) -> String {
        match self {
            Self::CodeBlock { language } => {
                let label = language
                    .as_deref()
                    .filter(|lang| !lang.is_empty())
                    .unwrap_or("code block");
                format!("Copied {}", label)
            }
            Self::Blockquote => "Copied quote".to_string(),
            Self::Math { .. } => "Copied math".to_string(),
            Self::Error => "Copied error".to_string(),
            Self::ToolOutput => "Copied output".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RawCopyTarget {
    pub kind: CopyTargetKind,
    pub content: String,
    pub start_raw_line: usize,
    pub end_raw_line: usize,
    pub badge_raw_line: usize,
}
