// Purpose: Accumulate styled paragraphs and quote lines and build code, display math and aligned list blocks.
// Invariants: Flush only nonempty spans, retain source LaTeX and pad ordered markers only at their own depth.
// Outbound module/file tree:
// crates/jcode-render-core/src/markdown/blocks.rs
// ├── crates/jcode-render-core/src/math.rs
// └── crates/jcode-render-core/src/model.rs
// Inbound consuming file tree:
// crates/jcode-render-core/src/markdown/blocks.rs
// └── crates/jcode-render-core/src/markdown.rs
use crate::model::{
    Alignment, Block, BlockKind, Document, FillRole, StyleRole, StyledLine, StyledSpan, TextAttrs,
};

#[derive(Clone, Copy, Default)]
pub(super) struct InlineStyle {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    /// Whether this text is the label of a link. Carried here rather than
    /// inferred at the end tag because the label's spans are emitted while the
    /// link is open, and a front-end cannot tell a link's text from ordinary
    /// prose after the fact: the destination is appended as a separate dim
    /// span, so without this the clickable-looking part of `[docs](url)` was
    /// indistinguishable from the sentence around it.
    pub(super) link: bool,
}

impl InlineStyle {
    pub(super) fn attrs(self) -> TextAttrs {
        TextAttrs {
            bold: self.bold,
            italic: self.italic,
            strikethrough: self.strike,
            underline: false,
        }
    }

    pub(super) fn role(self) -> StyleRole {
        if self.link {
            StyleRole::Link
        } else if self.bold {
            StyleRole::Strong
        } else {
            StyleRole::Text
        }
    }
}

pub(super) struct ListFrame {
    pub(super) ordered: bool,
    pub(super) next_number: u64,
    /// Block index in `doc.blocks` where this list's content begins, used to
    /// right-align ordered markers once the list's width is known.
    pub(super) start_block: usize,
    /// Nesting depth of this list (0 = outermost).
    pub(super) depth: usize,
}

/// Right-align ordered-list markers within a single list level, mirroring the
/// legacy renderer: when the list has multi-digit item numbers, shorter markers
/// are padded with leading spaces so the `.` separators line up and wrapped
/// continuation lines indent consistently.
///
/// Only markers at exactly `depth` indentation are touched, so nested lists
/// (which carry deeper indentation) are aligned by their own `End(List)`.
pub(super) fn align_ordered_markers(doc: &mut Document, start_block: usize, depth: usize) {
    let indent = "  ".repeat(depth);

    // First pass: find the widest digit run among this level's markers.
    let mut max_digits = 0usize;
    for block in doc.blocks.iter().skip(start_block) {
        if let Some(d) = ordered_marker_digits(block, &indent) {
            max_digits = max_digits.max(d);
        }
    }
    if max_digits <= 1 {
        return;
    }

    // Second pass: pad shorter markers.
    for block in doc.blocks.iter_mut().skip(start_block) {
        let Some(d) = ordered_marker_digits(block, &indent) else {
            continue;
        };
        let extra = max_digits - d;
        if extra == 0 {
            continue;
        }
        if let Some(first_span) = block
            .lines
            .first_mut()
            .and_then(|line| line.spans.first_mut())
        {
            // Insert padding right after the indent, before the digits.
            let rest = &first_span.text[indent.len()..];
            first_span.text = format!("{indent}{}{rest}", " ".repeat(extra));
        }
    }
}

/// If `block`'s first span is an ordered-list marker at exactly `indent`
/// (i.e. `{indent}{digits}. `), return the digit count.
fn ordered_marker_digits(block: &Block, indent: &str) -> Option<usize> {
    let text = &block.lines.first()?.spans.first()?.text;
    let rest = text.strip_prefix(indent)?;
    // Reject deeper-nested markers (extra leading spaces) and non-markers.
    if rest.starts_with(' ') {
        return None;
    }
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    if !rest[digits..].starts_with(". ") {
        return None;
    }
    Some(digits)
}

/// The block kind that inline content flushed in the current context belongs
/// to, based on enclosing blockquote/list nesting.
fn current_kind(blockquote_depth: usize, list_stack: &[ListFrame]) -> BlockKind {
    if blockquote_depth > 0 {
        BlockKind::BlockQuote
    } else if let Some(frame) = list_stack.last() {
        BlockKind::ListItem {
            ordered: frame.ordered,
            depth: list_stack.len().saturating_sub(1),
        }
    } else {
        BlockKind::Paragraph
    }
}

#[derive(Default)]
pub(super) struct Blocks {
    pub(super) doc: Document,
    // Inline accumulation for the block currently being built.
    pub(super) spans: Vec<StyledSpan>,
    // Blockquote line accumulation. Legacy emits one rendered line per source
    // line inside a quote (soft breaks split lines), so we buffer the lines and
    // emit a single BlockQuote block when the outermost quote closes.
    bq_lines: Vec<StyledLine>,
}

impl Blocks {
    pub(super) fn push(&mut self, kind: BlockKind, lines: Vec<StyledLine>) {
        if !lines.is_empty() {
            self.doc.blocks.push(Block::new(kind, lines));
        }
    }

    pub(super) fn flush(&mut self, kind: BlockKind, blockquote_depth: usize) {
        if self.spans.is_empty() {
            return;
        }
        if blockquote_depth > 0 {
            // Inside a quote: accumulate as a gutter-prefixed line. The block is
            // emitted when the outermost quote closes.
            let mut line = std::mem::take(&mut self.spans);
            line.insert(
                0,
                StyledSpan::new("│ ".repeat(blockquote_depth), StyleRole::Dim),
            );
            self.bq_lines.push(StyledLine::from_spans(line));
            return;
        }
        let line = StyledLine::aligned(std::mem::take(&mut self.spans), Alignment::Left);
        self.push(kind, vec![line]);
    }

    pub(super) fn flush_current(&mut self, depth: usize, list_stack: &[ListFrame]) {
        self.flush(current_kind(depth, list_stack), depth);
    }

    pub(super) fn finish_quote(&mut self) {
        let lines = std::mem::take(&mut self.bq_lines);
        self.push(BlockKind::BlockQuote, lines);
    }

    pub(super) fn push_code(&mut self, code_buf: &str, language: Option<String>) {
        let lines: Vec<StyledLine> = code_buf
            .trim_end_matches('\n')
            .split('\n')
            .map(|l| {
                StyledLine::from_spans(vec![StyledSpan {
                    text: l.to_string(),
                    latex: None,
                    role: StyleRole::Code,
                    fill: FillRole::Code,
                    attrs: TextAttrs::none(),
                }])
            })
            .collect();
        self.push(BlockKind::CodeBlock { language }, lines);
    }

    pub(super) fn push_math(&mut self, math: &str) {
        let mut lines: Vec<StyledLine> = crate::math::render_display_latex(math)
            .into_iter()
            .map(|l| StyledLine::from_spans(vec![StyledSpan::new(l, StyleRole::Math)]))
            .collect();
        if lines.is_empty() {
            lines.push(StyledLine::from_spans(vec![StyledSpan::new(
                String::new(),
                StyleRole::Math,
            )]));
        }
        self.push(BlockKind::MathDisplay, lines);
        if let Some(block) = self.doc.blocks.last_mut() {
            block.latex = Some(math.to_string());
        }
    }
}
