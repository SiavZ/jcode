// Purpose: Hold parser state, flush pending spans and finalize structured block alignment.
// Invariants: Snapshot settings once per render and normalize separators before centering completed ranges.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-render-core/src/model.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// └── crates/jcode-tui-markdown/src/render_state/inline.rs
use super::*;

mod blocks;
mod code;
mod inline;

#[derive(Default)]
pub(super) struct RenderState {
    max_width: Option<usize>,
    show_link_urls: bool,
    prose_color: Option<Color>,
    visible_range: Option<std::ops::Range<usize>>,
    pub(super) lines: Vec<Line<'static>>,
    current_spans: Vec<Span<'static>>,
    streaming_mode: bool,
    deferred_mermaid_mode: bool,
    spacing_mode: MarkdownSpacingMode,
    latex_mode: LatexRenderingMode,
    latex_hint_shown: bool,
    bold: bool,
    italic: bool,
    // True while inside an emphasis run that opened with the reasoning sentinel.
    // Smart-punctuation (e.g. apostrophes) splits a single reasoning line into
    // multiple text events; only the first carries the sentinel, so we latch the
    // dim/italic styling for the whole emphasis span.
    reasoning_emphasis: bool,
    strike: bool,
    in_code_block: bool,
    code_block_lang: Option<String>,
    code_block_content: String,
    code_block_start_line: usize,
    heading_level: Option<u8>,
    blockquote_depth: usize,
    blockquote_starts: Vec<usize>,
    list_stack: Vec<ListRenderState>,
    link_targets: Vec<(String, bool)>,
    in_image: bool,
    image_url: Option<String>,
    image_alt: String,
    in_definition_list: bool,
    in_definition_item: bool,
    in_footnote_definition: bool,
    centered_blocks: CenteredStructuredBlockState,
    in_table: bool,
    table_row: Vec<String>,
    table_rows: Vec<Vec<String>>,
    // Per-column alignment from the delimiter row. Carried so a numeric column
    // the author right-aligned is not silently re-read as left-aligned.
    table_alignments: Vec<jcode_render_core::Alignment>,
    current_cell: String,
    pub(super) dbg_headings: usize,
    pub(super) dbg_code_blocks: usize,
    pub(super) dbg_mermaid_blocks: usize,
    pub(super) dbg_tables: usize,
    pub(super) dbg_list_items: usize,
    pub(super) dbg_blockquotes: usize,
}

impl RenderState {
    pub(super) fn new(
        max_width: Option<usize>,
        show_link_urls: bool,
        prose_color: Option<Color>,
        visible_range: Option<std::ops::Range<usize>>,
    ) -> Self {
        Self {
            max_width,
            show_link_urls,
            prose_color,
            streaming_mode: visible_range.is_none() && streaming_render_context_enabled(),
            visible_range,
            deferred_mermaid_mode: deferred_mermaid_render_context_enabled(),
            spacing_mode: effective_markdown_spacing_mode(),
            // Image rendering is deferred to a background worker (see #735), so it is
            // safe to keep in streaming mode: an uncached formula emits a lightweight
            // pending placeholder and upgrades once the worker finishes.
            latex_mode: config_snapshot().latex_rendering,
            ..Self::default()
        }
    }

    fn at_top_level(&self) -> bool {
        self.blockquote_depth == 0
            && self.list_stack.is_empty()
            && !self.in_definition_list
            && !self.in_footnote_definition
    }

    fn flush(&mut self) {
        flush_current_line_with_alignment(
            &mut self.lines,
            &mut self.current_spans,
            structured_markdown_alignment(
                self.blockquote_depth,
                &self.list_stack,
                self.in_definition_list,
                self.in_footnote_definition,
            ),
        );
    }
    pub(super) fn finish(&mut self) {
        // Flush remaining spans
        self.flush();

        finalize_centered_structured_blocks(&mut self.centered_blocks, self.lines.len());

        normalize_block_separators(&mut self.lines);

        if center_code_blocks()
            && let Some(width) = self.max_width
        {
            center_structured_block_ranges(&mut self.lines, width, &self.centered_blocks.ranges);
        }
    }
}
