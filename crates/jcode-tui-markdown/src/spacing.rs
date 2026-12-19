// Purpose: Compute continuation prefixes, quote gutters and blank separators between Markdown blocks.
// Invariants: Measure marker display width and preserve the blank rows reserved for images.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/checkpoint_tests.rs
// ├── crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/placeholders.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// └── crates/jcode-tui-markdown/src/render_state/inline.rs
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MarkdownBlockKind {
    Heading,
    Paragraph,
    List,
    BlockQuote,
    DefinitionList,
    CodeBlock,
    DisplayMath,
    Rule,
    HtmlBlock,
    Table,
}

pub(super) fn spacing_separates_after(kind: MarkdownBlockKind, mode: MarkdownSpacingMode) -> bool {
    match mode {
        MarkdownSpacingMode::Compact => !matches!(kind, MarkdownBlockKind::Heading),
        MarkdownSpacingMode::Document => true,
    }
}

pub(super) fn line_is_blank(line: &Line<'_>) -> bool {
    line.spans.is_empty()
        || line
            .spans
            .iter()
            .all(|span| span.content.as_ref().is_empty())
}

fn rendered_task_marker_width(text: &str) -> Option<(usize, &str)> {
    if let Some(rest) = text.strip_prefix("[x] ") {
        return Some((UnicodeWidthStr::width("[x] "), rest));
    }
    if let Some(rest) = text.strip_prefix("[ ] ") {
        return Some((UnicodeWidthStr::width("[ ] "), rest));
    }
    None
}

fn rendered_list_marker_width(text: &str) -> Option<usize> {
    if let Some(rest) = text.strip_prefix("• ") {
        let mut width = UnicodeWidthStr::width("• ");
        if let Some((task_width, task_rest)) = rendered_task_marker_width(rest)
            && !task_rest.is_empty()
        {
            width += task_width;
        }
        return (!rest.is_empty()).then_some(width);
    }

    let digit_count = text.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digit_count == 0 {
        return None;
    }

    let suffix = text.get(digit_count..)?;
    let rest = suffix.strip_prefix(". ")?;
    let mut width = digit_count + UnicodeWidthStr::width(". ");
    if let Some((task_width, task_rest)) = rendered_task_marker_width(rest)
        && !task_rest.is_empty()
    {
        width += task_width;
    }
    (!rest.is_empty()).then_some(width)
}

pub(super) fn repeated_gutter_prefix(line: &Line<'static>) -> Option<(Vec<Span<'static>>, usize)> {
    let plain = line_plain_text(line);
    let mut leading_width = 0usize;
    let mut prefix_bytes = 0usize;
    for ch in plain.chars() {
        if ch.is_whitespace() {
            leading_width += unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            prefix_bytes += ch.len_utf8();
        } else {
            break;
        }
    }

    let mut rest = &plain[prefix_bytes..];
    let mut gutter_count = 0usize;
    while let Some(next) = rest.strip_prefix("│ ") {
        gutter_count += 1;
        rest = next;
    }
    let gutter_width = gutter_count * UnicodeWidthStr::width("│ ");
    let base_prefix_width = leading_width + gutter_width;

    if let Some(marker_width) = rendered_list_marker_width(rest) {
        let total_width = base_prefix_width + marker_width;
        if total_width > 0 {
            let mut spans = leading_spans_for_display_width(line, base_prefix_width);
            spans.push(Span::raw(" ".repeat(marker_width)));
            return Some((spans, total_width));
        }
    }

    if gutter_count > 0 {
        return Some((
            leading_spans_for_display_width(line, base_prefix_width),
            base_prefix_width,
        ));
    }

    if leading_width > 0 && line.alignment == Some(Alignment::Left) {
        return Some((
            leading_spans_for_display_width(line, leading_width),
            leading_width,
        ));
    }

    None
}

fn leading_spans_for_display_width(
    line: &Line<'static>,
    target_width: usize,
) -> Vec<Span<'static>> {
    if target_width == 0 {
        return Vec::new();
    }

    let mut spans = Vec::new();
    let mut collected_width = 0usize;

    for span in &line.spans {
        if collected_width >= target_width {
            break;
        }

        let mut text = String::new();
        let mut span_width = 0usize;
        for ch in span.content.chars() {
            let ch_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if collected_width + span_width + ch_width > target_width {
                break;
            }
            text.push(ch);
            span_width += ch_width;
        }

        if !text.is_empty() {
            spans.push(Span::styled(text, span.style));
            collected_width += span_width;
        }
    }

    spans
}

fn push_blank_separator(lines: &mut Vec<Line<'static>>) {
    if lines.last().map(line_is_blank).unwrap_or(false) {
        return;
    }
    lines.push(Line::default());
}

pub(super) fn push_block_separator(
    lines: &mut Vec<Line<'static>>,
    kind: MarkdownBlockKind,
    mode: MarkdownSpacingMode,
) {
    if spacing_separates_after(kind, mode) {
        push_blank_separator(lines);
    }
}

pub(super) fn normalize_block_separators(lines: &mut Vec<Line<'static>>) {
    let mut normalized: Vec<Line<'static>> = Vec::with_capacity(lines.len());
    let mut previous_blank = true;
    // Blank lines that belong to an image/diagram placeholder body. The
    // marker line is followed by `rows - 1` intentionally blank lines that the
    // draw step paints the image over, and the region scan
    // (`compute_image_regions`) sizes the image by the blank run following the
    // marker. Collapsing that run shrinks the rendered diagram to a sliver, so
    // it must survive separator normalization verbatim.
    let mut preserve_blanks: usize = 0;
    // Prefix of `normalized` that trailing-blank trimming must not touch:
    // a placeholder body can legitimately end the rendered text.
    let mut protected_len = 0usize;

    for line in lines.drain(..) {
        let is_blank = line_is_blank(&line);
        if is_blank {
            if preserve_blanks > 0 {
                preserve_blanks -= 1;
                normalized.push(Line::default());
                protected_len = normalized.len();
                previous_blank = true;
                continue;
            }
            if previous_blank {
                continue;
            }
            normalized.push(Line::default());
        } else {
            preserve_blanks =
                if let Some((_, rows, _)) = mermaid::parse_inline_image_placeholder(&line) {
                    rows.saturating_sub(1) as usize
                } else if mermaid::parse_image_placeholder(&line).is_some() {
                    // Crop-style markers (video export) do not encode their
                    // height; keep every directly following blank fill line.
                    usize::MAX
                } else {
                    0
                };
            normalized.push(line);
        }
        previous_blank = is_blank;
    }

    while normalized.len() > protected_len && normalized.last().map(line_is_blank).unwrap_or(false)
    {
        normalized.pop();
    }

    *lines = normalized;
}
pub(super) fn apply_inline_decorations(mut style: Style, strike: bool, in_link: bool) -> Style {
    if strike {
        style = style.crossed_out();
    }
    if in_link {
        style = style.fg(link_fg()).underlined();
    }
    style
}

pub(super) fn ensure_blockquote_prefix(
    current_spans: &mut Vec<Span<'static>>,
    blockquote_depth: usize,
) {
    if blockquote_depth == 0 || !current_spans.is_empty() {
        return;
    }
    let prefix = "│ ".repeat(blockquote_depth);
    current_spans.push(Span::styled(prefix, Style::default().fg(md_dim_color())));
}

pub(super) fn with_blockquote_prefix(
    line: Line<'static>,
    blockquote_depth: usize,
) -> Line<'static> {
    if blockquote_depth == 0 {
        return line;
    }
    let mut spans = vec![Span::styled(
        "│ ".repeat(blockquote_depth),
        Style::default().fg(md_dim_color()),
    )];
    let alignment = line.alignment;
    spans.extend(line.spans);
    let line = Line::from(spans);
    match alignment {
        Some(align) => line.alignment(align),
        None => line.left_aligned(),
    }
}

/// Decorate internal spacing only after the quote closes, so its final block
/// separator stays outside the gutter. Inner quotes close first and retain
/// their deeper gutters when the enclosing quote is finished.
pub(super) fn fill_blockquote_separators(lines: &mut [Line<'static>], depth: usize) {
    let Some(last_content) = lines.iter().rposition(|line| !line_is_blank(line)) else {
        return;
    };
    let mut image_rows = 0usize;
    for line in &mut lines[..=last_content] {
        if line_is_blank(line) {
            if image_rows > 0 {
                image_rows -= 1;
            } else {
                *line = with_blockquote_prefix(Line::default(), depth);
            }
        } else {
            // Image placeholder fill rows are reserved for the image renderer,
            // not paragraph spacing. Keep their blank-run geometry intact.
            image_rows = if let Some((_, rows, _)) = mermaid::parse_inline_image_placeholder(line) {
                rows.saturating_sub(1) as usize
            } else if mermaid::parse_image_placeholder(line).is_some() {
                usize::MAX
            } else {
                0
            };
        }
    }
}
