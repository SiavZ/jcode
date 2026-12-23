// Purpose: Center contiguous structured blocks and align ordered list markers within each list.
// Invariants: Measure visible cells, preserve quote gutters and leave ordinary paragraph alignment unset.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_builder.rs
// └── crates/jcode-tui/src/tui/ui_prepare/streaming.rs
use super::*;

pub(super) fn flush_current_line_with_alignment(
    lines: &mut Vec<Line<'static>>,
    current_spans: &mut Vec<Span<'static>>,
    alignment: Option<Alignment>,
) {
    if !current_spans.is_empty() {
        let line = Line::from(std::mem::take(current_spans));
        lines.push(match alignment {
            Some(align) => line.alignment(align),
            None => line,
        });
    }
}

pub(super) fn enter_centered_structured_block(
    state: &mut CenteredStructuredBlockState,
    current_line: usize,
) {
    if state.depth == 0 {
        state.start_line = Some(current_line);
    }
    state.depth = state.depth.saturating_add(1);
}

pub(super) fn exit_centered_structured_block(
    state: &mut CenteredStructuredBlockState,
    current_line: usize,
) {
    if state.depth == 0 {
        return;
    }
    state.depth = state.depth.saturating_sub(1);
    if state.depth == 0
        && let Some(start) = state.start_line.take()
        && current_line > start
    {
        state.ranges.push(start..current_line);
    }
}

pub(super) fn record_centered_independent_block(
    state: &mut CenteredStructuredBlockState,
    start_line: usize,
    end_line: usize,
) {
    if state.depth == 0 && end_line > start_line {
        state.ranges.push(start_line..end_line);
    }
}

pub(super) fn finalize_centered_structured_blocks(
    state: &mut CenteredStructuredBlockState,
    current_line: usize,
) {
    if state.depth > 0 {
        state.depth = 0;
        if let Some(start) = state.start_line.take()
            && current_line > start
        {
            state.ranges.push(start..current_line);
        }
    }
}

pub(super) fn center_structured_block_ranges(
    lines: &mut [Line<'static>],
    width: usize,
    ranges: &[std::ops::Range<usize>],
) {
    if width == 0 {
        return;
    }

    for range in ranges {
        if range.start >= range.end || range.end > lines.len() {
            continue;
        }

        let run = &mut lines[range.start..range.end];
        let max_line_width = run
            .iter()
            .filter(|line| !line_is_blank(line))
            .map(Line::width)
            .max()
            .unwrap_or(0);
        let pad = width.saturating_sub(max_line_width) / 2;
        if pad > 0 {
            let pad_str = " ".repeat(pad);
            for line in run {
                if line_is_blank(line) {
                    continue;
                }
                line.spans.insert(0, Span::raw(pad_str.clone()));
                line.alignment = Some(Alignment::Left);
            }
        }
    }
}

fn leading_raw_padding_width(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .take_while(|span| {
            span.style == Style::default()
                && !span.content.is_empty()
                && span.content.chars().all(|ch| ch == ' ')
        })
        .map(|span| UnicodeWidthStr::width(span.content.as_ref()))
        .sum()
}

fn strip_leading_raw_padding(line: &mut Line<'static>, trim_width: usize) {
    if trim_width == 0 {
        return;
    }

    let mut remaining = trim_width;
    while remaining > 0 && !line.spans.is_empty() {
        let span = &line.spans[0];
        let is_raw_padding = span.style == Style::default()
            && !span.content.is_empty()
            && span.content.chars().all(|ch| ch == ' ');
        if !is_raw_padding {
            break;
        }

        let span_width = UnicodeWidthStr::width(span.content.as_ref());
        if span_width <= remaining {
            line.spans.remove(0);
            remaining -= span_width;
            continue;
        }

        let keep = span_width.saturating_sub(remaining);
        line.spans[0].content = " ".repeat(keep).into();
        remaining = 0;
    }
}

fn blockquote_gutter_width(text: &str) -> (usize, &str) {
    let mut rest = text;
    let mut width = 0usize;
    while let Some(next) = rest.strip_prefix("│ ") {
        width += UnicodeWidthStr::width("│ ");
        rest = next;
    }
    (width, rest)
}

fn ordered_marker_components(text: &str) -> Option<(usize, usize)> {
    let indent_width = text.chars().take_while(|ch| *ch == ' ').count();
    let suffix = text.get(indent_width..)?;
    let digit_count = suffix.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digit_count == 0 {
        return None;
    }
    let rest = suffix.get(digit_count..)?;
    rest.strip_prefix(". ")?;
    Some((indent_width, digit_count))
}

fn ordered_marker_info(line: &Line<'_>) -> Option<(usize, usize, usize)> {
    let plain = line_plain_text(line);
    let leading_width = plain
        .chars()
        .take_while(|ch: &char| ch.is_whitespace())
        .count();
    let rest = plain.get(leading_width..)?;
    let (gutter_width, rest) = blockquote_gutter_width(rest);
    let (indent_width, digit_count) = ordered_marker_components(rest)?;
    Some((leading_width + gutter_width, indent_width, digit_count))
}

fn pad_ordered_marker_line(
    line: &mut Line<'static>,
    marker_prefix_width: usize,
    indent_width: usize,
    extra_pad: usize,
) {
    if extra_pad == 0 {
        return;
    }

    let mut consumed_width = 0usize;
    for span in &mut line.spans {
        let span_width = UnicodeWidthStr::width(span.content.as_ref());
        if consumed_width + span_width <= marker_prefix_width {
            consumed_width += span_width;
            continue;
        }

        let content = span.content.as_ref();
        let indent_prefix = " ".repeat(indent_width);
        if let Some(rest) = content.strip_prefix(&indent_prefix) {
            let digit_count = rest.chars().take_while(|ch| ch.is_ascii_digit()).count();
            if digit_count > 0 {
                let mut updated = indent_prefix;
                updated.push_str(&" ".repeat(extra_pad));
                updated.push_str(rest);
                span.content = updated.into();
            }
        }
        break;
    }
}

pub(super) fn align_ordered_list_markers(
    lines: &mut [Line<'static>],
    item_starts: &[usize],
    max_digits: usize,
) {
    if max_digits <= 1 {
        return;
    }

    for &line_idx in item_starts {
        let Some(line) = lines.get_mut(line_idx) else {
            continue;
        };
        let Some((marker_prefix_width, indent_width, digit_count)) = ordered_marker_info(line)
        else {
            continue;
        };
        let extra_pad = max_digits.saturating_sub(digit_count);
        pad_ordered_marker_line(line, marker_prefix_width, indent_width, extra_pad);
    }
}

pub fn recenter_structured_blocks_for_display(lines: &mut [Line<'static>], width: usize) {
    if width == 0 {
        return;
    }

    let mut idx = 0usize;
    while idx < lines.len() {
        let is_structured =
            !line_is_blank(&lines[idx]) && lines[idx].alignment == Some(Alignment::Left);
        if !is_structured {
            idx += 1;
            continue;
        }

        let start = idx;
        while idx < lines.len()
            && !line_is_blank(&lines[idx])
            && lines[idx].alignment == Some(Alignment::Left)
        {
            idx += 1;
        }

        let run = &mut lines[start..idx];
        let common_pad = run.iter().map(leading_raw_padding_width).min().unwrap_or(0);
        if common_pad > 0 {
            for line in run.iter_mut() {
                strip_leading_raw_padding(line, common_pad);
            }
        }

        let max_line_width = run.iter().map(Line::width).max().unwrap_or(0);
        let pad = width.saturating_sub(max_line_width) / 2;
        if pad > 0 {
            let pad_str = " ".repeat(pad);
            for line in run.iter_mut() {
                line.spans.insert(0, Span::raw(pad_str.clone()));
                line.alignment = Some(Alignment::Left);
            }
        }
    }
}

pub(super) fn structured_markdown_alignment(
    blockquote_depth: usize,
    list_stack: &[ListRenderState],
    in_definition_list: bool,
    in_footnote_definition: bool,
) -> Option<Alignment> {
    if blockquote_depth > 0
        || !list_stack.is_empty()
        || in_definition_list
        || in_footnote_definition
    {
        Some(Alignment::Left)
    } else {
        None
    }
}
