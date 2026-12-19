// Purpose: Turn extended Markdown events into blocks, styled spans, raw table cells and link labels.
// Invariants: Escape currency before normalizing math and tag new blocks with the shallower list depth across each event.
// Outbound module/file tree:
// crates/jcode-render-core/src/markdown.rs
// ├── crates/jcode-render-core/src/markdown/blocks.rs
// ├── crates/jcode-render-core/src/math.rs
// ├── crates/jcode-render-core/src/model.rs
// ├── crates/jcode-render-core/src/preprocess.rs
// └── external: pulldown-cmark [runtime]
// Inbound consuming file tree:
// crates/jcode-render-core/src/markdown.rs
// ├── crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-render-core/src/tests.rs
// ├── crates/jcode-render-core/tests/latex_robustness/markdown.rs
// ├── crates/jcode-render-core/tests/latex_streaming_regressions.rs
// └── crates/jcode-tui-markdown/src/render_core_adapter.rs
//! Markdown -> backend-neutral [`Document`].
//!
//! This mirrors the *semantics* of the TUI markdown renderer
//! (`jcode-tui-markdown`) but emits the neutral [`crate::model`] types instead
//! of `ratatui` spans. Front-ends adapt the document to their backend and may
//! wrap it with [`crate::wrap`].
//!
//! Scope note: this is the shared foundation. It currently covers headings,
//! paragraphs, inline emphasis/strong/strike/code, fenced & indented code
//! blocks, blockquotes, ordered/unordered (incl. nested) lists, thematic
//! breaks, links, raw HTML passthrough, tables, and terminal-friendly math.

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::model::{
    Alignment, Block, BlockKind, Document, FillRole, StyleRole, StyledLine, StyledSpan, TextAttrs,
};

mod blocks;
use blocks::{Blocks, InlineStyle, ListFrame, align_ordered_markers};

/// Presentation options for backend-neutral Markdown parsing.
#[derive(Debug, Clone, Copy)]
pub struct MarkdownParseOptions {
    /// Append destinations after link labels. Defaults to true for compatibility
    /// with callers of [`parse_markdown`]. Front-ends may opt out explicitly.
    pub show_link_urls: bool,
}

impl Default for MarkdownParseOptions {
    fn default() -> Self {
        Self {
            show_link_urls: true,
        }
    }
}

/// Parse markdown into a backend-neutral [`Document`], including link URLs.
pub fn parse_markdown(text: &str) -> Document {
    parse_markdown_with_options(text, MarkdownParseOptions::default())
}

#[cfg(test)]
#[test]
fn link_urls_option_preserves_core_default_and_link_style() {
    let source = "[docs](https://example.com) and [empty]()";
    let plain = |doc: &Document| {
        doc.blocks
            .iter()
            .flat_map(|block| &block.lines)
            .map(StyledLine::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        plain(&parse_markdown(source)),
        "docs (https://example.com) and empty"
    );
    for show_link_urls in [false, true] {
        let doc = parse_markdown_with_options(source, MarkdownParseOptions { show_link_urls });
        assert_eq!(
            plain(&doc),
            if show_link_urls {
                "docs (https://example.com) and empty"
            } else {
                "docs and empty"
            }
        );
        assert!(
            doc.blocks
                .iter()
                .flat_map(|block| &block.lines)
                .flat_map(|line| &line.spans)
                .any(|span| { span.text == "docs" && span.role == StyleRole::Link })
        );
    }
}

/// Parse Markdown with explicit presentation options.
pub fn parse_markdown_with_options(text: &str, config: MarkdownParseOptions) -> Document {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_MATH);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_GFM);
    options.insert(Options::ENABLE_SMART_PUNCTUATION);
    options.insert(Options::ENABLE_DEFINITION_LIST);

    // Currency must be escaped before normalizing `\(...\)` to `$...$`.
    // Otherwise numeric LaTeX such as `\(1\)` becomes `$1$` and is then
    // mistaken for a price by the currency guard.
    let escaped = crate::preprocess::escape_currency_dollars(text);
    let normalized = crate::preprocess::normalize_latex_math(&escaped);
    let parser = Parser::new_ext(&normalized, options);

    let mut blocks = Blocks::default();
    let mut style = InlineStyle::default();

    // Block context.
    let mut heading_level: Option<u8> = None;
    let mut blockquote_depth = 0usize;
    let mut list_stack: Vec<ListFrame> = Vec::new();

    // Code block accumulation.
    let mut in_code_block = false;
    let mut code_lang: Option<String> = None;
    let mut code_buf = String::new();

    // Pending list-item marker prefix to emit when the item's first inline
    // text arrives.
    let mut pending_item_marker: Option<String> = None;

    // Table accumulation. While `in_table`, inline text is collected into the
    // current cell (as raw text) rather than styled spans, mirroring the legacy
    // renderer which lays tables out by width.
    let mut in_table = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut table_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut table_alignments: Vec<Alignment> = Vec::new();

    // Link destinations (stack for nesting); appended as a dim ` (url)` suffix
    // after the link text, mirroring the legacy renderer.
    let mut link_targets: Vec<String> = Vec::new();
    // Image alt-text accumulation.
    let mut in_image = false;
    let mut image_url: Option<String> = None;
    let mut image_alt = String::new();

    for event in parser {
        // How deep in lists we were before and after this event. Blocks a
        // single event emits belong to the *shallower* of the two: the
        // paragraph flushed when a nested list opens is the parent item's
        // text, not the new list's.
        let depth_before = list_stack.len();
        let first_new_block = blocks.doc.blocks.len();
        match event {
            // ---- block starts ----
            Event::Start(Tag::Heading { level, .. }) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
                heading_level = Some(level as u8);
            }
            Event::Start(Tag::Paragraph) => {
                // marker (if any) is emitted lazily on first text
            }
            Event::Start(Tag::BlockQuote(_)) => {
                blocks.flush_current(blockquote_depth, &list_stack);
                blockquote_depth += 1;
            }
            Event::Start(Tag::List(first)) => {
                blocks.flush_current(blockquote_depth, &list_stack);
                let depth = list_stack.len();
                list_stack.push(ListFrame {
                    ordered: first.is_some(),
                    next_number: first.unwrap_or(1),
                    start_block: blocks.doc.blocks.len(),
                    depth,
                });
            }
            Event::Start(Tag::Item) => {
                let depth = list_stack.len().saturating_sub(1);
                let indent = "  ".repeat(depth);
                let marker = if let Some(frame) = list_stack.last_mut() {
                    if frame.ordered {
                        let n = frame.next_number;
                        frame.next_number += 1;
                        format!("{indent}{n}. ")
                    } else {
                        format!("{indent}• ")
                    }
                } else {
                    String::new()
                };
                pending_item_marker = Some(marker);
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                blocks.flush_current(blockquote_depth, &list_stack);
                in_code_block = true;
                code_buf.clear();
                code_lang = match kind {
                    CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
                    _ => None,
                };
            }
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::Start(Tag::Strong) => style.bold = true,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::Start(Tag::Link { dest_url, .. }) => {
                style.link = true;
                link_targets.push(dest_url.to_string());
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = true;
                image_url = Some(dest_url.to_string());
                image_alt.clear();
            }

            // ---- footnote definitions ----
            Event::Start(Tag::FootnoteDefinition(label)) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
                blocks
                    .spans
                    .push(StyledSpan::new(format!("[^{label}]: "), StyleRole::Dim));
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
            }

            // ---- definition lists ----
            Event::Start(Tag::DefinitionListTitle) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
                blocks
                    .spans
                    .push(StyledSpan::new("• ".to_string(), StyleRole::Dim));
            }
            Event::End(TagEnd::DefinitionListTitle) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
            }
            Event::Start(Tag::DefinitionListDefinition) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
                blocks
                    .spans
                    .push(StyledSpan::new("  -> ".to_string(), StyleRole::Dim));
            }
            Event::End(TagEnd::DefinitionListDefinition) => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
            }

            // ---- tables ----
            Event::Start(Tag::Table(ref aligns)) => {
                blocks.flush_current(blockquote_depth, &list_stack);
                in_table = true;
                table_rows.clear();
                table_alignments = aligns
                    .iter()
                    .map(|align| match align {
                        pulldown_cmark::Alignment::Right => Alignment::Right,
                        pulldown_cmark::Alignment::Center => Alignment::Center,
                        _ => Alignment::Left,
                    })
                    .collect();
            }
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => {
                table_row.clear();
            }
            Event::Start(Tag::TableCell) => {
                current_cell.clear();
            }
            Event::End(TagEnd::TableCell) => {
                table_row.push(current_cell.trim().to_string());
                current_cell.clear();
            }
            Event::End(TagEnd::TableHead) | Event::End(TagEnd::TableRow) => {
                if !table_row.is_empty() {
                    table_rows.push(std::mem::take(&mut table_row));
                }
            }
            Event::End(TagEnd::Table) => {
                in_table = false;
                if !table_rows.is_empty() {
                    blocks.doc.blocks.push(Block::aligned_table(
                        std::mem::take(&mut table_rows),
                        std::mem::take(&mut table_alignments),
                    ));
                }
            }

            // ---- inline content ----
            Event::Text(t) => {
                if in_image {
                    image_alt.push_str(&t);
                } else if in_table {
                    current_cell.push_str(&t);
                } else if in_code_block {
                    code_buf.push_str(&t);
                } else {
                    if let Some(marker) = pending_item_marker.take() {
                        blocks.spans.push(StyledSpan::new(marker, StyleRole::Dim));
                    }
                    blocks.spans.push(StyledSpan {
                        text: t.to_string(),
                        latex: None,
                        role: style.role(),
                        fill: FillRole::None,
                        attrs: style.attrs(),
                    });
                }
            }
            Event::Code(t) => {
                if in_table {
                    current_cell.push_str(&t);
                } else {
                    if let Some(marker) = pending_item_marker.take() {
                        blocks.spans.push(StyledSpan::new(marker, StyleRole::Dim));
                    }
                    blocks.spans.push(StyledSpan {
                        text: t.to_string(),
                        latex: None,
                        role: StyleRole::Code,
                        fill: FillRole::Code,
                        attrs: TextAttrs::none(),
                    });
                }
            }
            Event::InlineMath(math) => {
                if in_table {
                    current_cell.push_str(&crate::math::render_inline_latex(&math));
                } else {
                    if let Some(marker) = pending_item_marker.take() {
                        blocks.spans.push(StyledSpan::new(marker, StyleRole::Dim));
                    }
                    blocks.spans.push(StyledSpan {
                        text: crate::math::render_inline_latex(&math),
                        latex: Some(math.to_string()),
                        role: StyleRole::Math,
                        fill: FillRole::None,
                        attrs: TextAttrs::none(),
                    });
                }
            }
            Event::DisplayMath(math) => {
                if in_table {
                    current_cell.push_str(&crate::math::render_inline_latex(&math));
                } else {
                    blocks.flush_current(blockquote_depth, &list_stack);
                    blocks.push_math(&math);
                }
            }
            Event::FootnoteReference(label) => {
                let text = format!("[^{label}]");
                if in_image {
                    image_alt.push_str(&text);
                } else if in_table {
                    current_cell.push_str(&text);
                } else {
                    blocks.spans.push(StyledSpan::new(text, StyleRole::Dim));
                }
            }
            Event::TaskListMarker(checked) => {
                let marker = if checked { "[x] " } else { "[ ] " };
                if in_table {
                    current_cell.push_str(marker);
                } else {
                    if let Some(m) = pending_item_marker.take() {
                        blocks.spans.push(StyledSpan::new(m, StyleRole::Dim));
                    }
                    blocks
                        .spans
                        .push(StyledSpan::new(marker.to_string(), StyleRole::Dim));
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if in_table {
                    current_cell.push(' ');
                } else if blockquote_depth > 0 {
                    // Inside a quote, a soft/hard break starts a new quoted line.
                    blocks.flush_current(blockquote_depth, &list_stack);
                } else {
                    blocks.spans.push(StyledSpan::plain(" "));
                }
            }
            Event::Html(raw) | Event::InlineHtml(raw) => {
                if in_table {
                    current_cell.push_str(&raw);
                } else {
                    blocks.spans.push(StyledSpan {
                        text: raw.to_string(),
                        latex: None,
                        role: StyleRole::Html,
                        fill: FillRole::None,
                        attrs: TextAttrs {
                            italic: true,
                            ..TextAttrs::none()
                        },
                    });
                }
            }
            Event::Rule => {
                blocks.flush(BlockKind::Paragraph, blockquote_depth);
                blocks.push(
                    BlockKind::ThematicBreak,
                    vec![StyledLine::from_spans(vec![StyledSpan::new(
                        "─".repeat(3),
                        StyleRole::Dim,
                    )])],
                );
            }

            // ---- block ends ----
            Event::End(TagEnd::Heading(_)) => {
                let level = heading_level.take().unwrap_or(1);
                // Headings render with strong role + bold across the line.
                for s in blocks.spans.iter_mut() {
                    s.role = StyleRole::Strong;
                    s.attrs.bold = true;
                }
                blocks.flush(BlockKind::Heading { level }, blockquote_depth);
            }
            Event::End(TagEnd::Paragraph) => {
                blocks.flush_current(blockquote_depth, &list_stack);
            }
            Event::End(TagEnd::Item) => {
                // Item with no paragraph child (tight list): flush inline buffer.
                if !blocks.spans.is_empty() {
                    blocks.flush_current(blockquote_depth, &list_stack);
                }
                pending_item_marker = None;
            }
            Event::End(TagEnd::List(_)) => {
                if let Some(frame) = list_stack.pop()
                    && frame.ordered
                {
                    align_ordered_markers(&mut blocks.doc, frame.start_block, frame.depth);
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                blockquote_depth = blockquote_depth.saturating_sub(1);
                if blockquote_depth == 0 {
                    blocks.finish_quote();
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                blocks.push_code(&code_buf, code_lang.take());
                in_code_block = false;
                code_buf.clear();
            }
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::End(TagEnd::Strikethrough) => style.strike = false,
            Event::End(TagEnd::Link) => {
                style.link = false;
                if let Some(url) = link_targets.pop()
                    && config.show_link_urls
                    && !url.is_empty()
                {
                    blocks
                        .spans
                        .push(StyledSpan::new(format!(" ({url})"), StyleRole::Dim));
                }
            }
            Event::End(TagEnd::Image) => {
                let alt = if image_alt.trim().is_empty() {
                    "image".to_string()
                } else {
                    image_alt.trim().to_string()
                };
                let label = match image_url.take() {
                    Some(url) => format!("[image: {alt}] ({url})"),
                    None => format!("[image: {alt}]"),
                };
                in_image = false;
                image_alt.clear();
                if in_table {
                    current_cell.push_str(&label);
                } else {
                    blocks.spans.push(StyledSpan::new(label, StyleRole::Dim));
                }
            }

            _ => {}
        }
        let depth = depth_before.min(list_stack.len());
        if depth > 0 {
            for block in blocks.doc.blocks.iter_mut().skip(first_new_block) {
                block.list_depth = depth;
            }
        }
    }

    // Trailing inline buffer.
    blocks.flush(BlockKind::Paragraph, blockquote_depth);

    blocks.doc
}
