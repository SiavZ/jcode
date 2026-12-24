// Purpose: Wrap composer text by terminal cells and convert between characters, columns and rows.
// Invariants: Image tags and voice text change styling only and never the wrapped geometry of the input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/input_wrapping.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/attachment.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
use super::super::rainbow_prompt_color;
#[cfg(test)]
use super::super::user_color;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;
#[cfg(test)]
use ratatui::widgets::Paragraph;

/// The idle resume composer uses the live input wrapper, but never reads the
/// currently open session's draft, queue, selection, or cursor state.
#[cfg(test)]
pub(crate) fn draw_preview_input(frame: &mut Frame, area: Rect, next_prompt: usize) {
    let number = next_prompt.to_string();
    let prompt = "> ";
    let prompt_len = number.len() + prompt.len();
    let line_width = (area.width as usize).saturating_sub(prompt_len);
    if area.height == 0 || line_width == 0 {
        return;
    }
    let (lines, _, _) = wrap_input_text_with_images(
        "",
        0,
        line_width,
        &number,
        prompt,
        user_color(),
        prompt_len,
        &|_, _| false,
    );
    frame.render_widget(Paragraph::new(lines), area);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WrappedInputSegment {
    pub(super) text: String,
    pub(super) start_char: usize,
    pub(super) end_char: usize,
    pub(super) display_width: usize,
}

/// Wrapped/raw text plus the wrapped-to-raw line map for the composer's
/// copy-selection snapshot. Wrapped rows mirror `wrap_input_segments` exactly
/// (the same function that lays out the rendered rows), while raw lines are
/// the logical `\n`-separated input lines, so copying a selection that spans
/// a soft wrap yields the original text without injected line breaks.
pub(super) fn input_copy_snapshot_parts(
    input: &str,
    line_width: usize,
) -> (Vec<String>, Vec<String>, Vec<super::super::WrappedLineMap>) {
    use unicode_width::UnicodeWidthChar;

    let segments = wrap_input_segments(input, line_width);
    let raw_lines: Vec<String> = input.split('\n').map(str::to_owned).collect();

    // (raw_line, display_col) at each char boundary of the input.
    let mut boundaries = Vec::with_capacity(input.chars().count() + 1);
    let mut raw_line = 0usize;
    let mut col = 0usize;
    boundaries.push((raw_line, col));
    for ch in input.chars() {
        if ch == '\n' {
            raw_line += 1;
            col = 0;
        } else {
            col += ch.width().unwrap_or(0);
        }
        boundaries.push((raw_line, col));
    }

    let mut wrapped_plain = Vec::with_capacity(segments.len());
    let mut line_map = Vec::with_capacity(segments.len());
    for segment in &segments {
        let (raw_line, start_col) = boundaries
            .get(segment.start_char)
            .copied()
            .unwrap_or((0, 0));
        line_map.push(super::super::WrappedLineMap {
            raw_line,
            start_col,
            end_col: start_col + segment.display_width,
        });
        wrapped_plain.push(segment.text.clone());
    }
    (wrapped_plain, raw_lines, line_map)
}

pub(super) fn wrap_input_segments(input: &str, line_width: usize) -> Vec<WrappedInputSegment> {
    use unicode_width::UnicodeWidthChar;

    let chars: Vec<char> = input.chars().collect();
    if chars.is_empty() {
        return vec![WrappedInputSegment {
            text: String::new(),
            start_char: 0,
            end_char: 0,
            display_width: 0,
        }];
    }

    let mut segments = Vec::new();
    let mut pos = 0;
    let mut char_count = 0;

    while pos <= chars.len() {
        let newline_pos = chars[pos..].iter().position(|&c| c == '\n');
        let segment_end = match newline_pos {
            Some(rel_pos) => pos + rel_pos,
            None => chars.len(),
        };

        let segment = &chars[pos..segment_end];
        let mut seg_pos = 0;
        loop {
            let mut display_width = 0;
            let mut end = seg_pos;
            while end < segment.len() {
                let cw = segment[end].width().unwrap_or(0);
                if display_width + cw > line_width {
                    break;
                }
                display_width += cw;
                end += 1;
            }
            if end == seg_pos && seg_pos < segment.len() {
                end = seg_pos + 1;
                display_width = segment[seg_pos].width().unwrap_or(0);
            }

            let text: String = segment[seg_pos..end].iter().collect();
            let start_char = char_count;
            let end_char = char_count + (end - seg_pos);
            segments.push(WrappedInputSegment {
                text,
                start_char,
                end_char,
                display_width,
            });
            char_count = end_char;

            if end >= segment.len() {
                break;
            }
            seg_pos = end;
        }

        if newline_pos.is_some() {
            char_count += 1;
            pos = segment_end + 1;
        } else {
            break;
        }
    }

    segments
}

pub(super) fn cursor_col_for_segment(
    segment: &WrappedInputSegment,
    cursor_char_pos: usize,
) -> usize {
    use unicode_width::UnicodeWidthChar;

    let chars_before = cursor_char_pos.saturating_sub(segment.start_char);
    segment
        .text
        .chars()
        .take(chars_before)
        .map(|c| c.width().unwrap_or(0))
        .sum()
}

pub(super) fn char_offset_for_clicked_column(
    text: &str,
    target_col: usize,
    display_width: usize,
) -> usize {
    use unicode_width::UnicodeWidthChar;

    if target_col >= display_width {
        return text.chars().count();
    }

    let mut display_col = 0;
    let mut chars_before = 0;
    for c in text.chars() {
        let cw = c.width().unwrap_or(0);
        if cw == 0 {
            chars_before += 1;
            continue;
        }
        if target_col < display_col + cw {
            if (target_col - display_col).saturating_mul(2) >= cw {
                chars_before += 1;
            }
            return chars_before;
        }
        display_col += cw;
        chars_before += 1;
    }

    chars_before
}

#[cfg(test)]
pub(crate) fn wrap_input_text<'a>(
    input: &str,
    cursor_pos: usize,
    line_width: usize,
    num_str: &str,
    prompt_char: &'a str,
    caret_color: Color,
    prompt_len: usize,
) -> (Vec<Line<'a>>, usize, usize) {
    wrap_input_text_with_images(
        input,
        cursor_pos,
        line_width,
        num_str,
        prompt_char,
        caret_color,
        prompt_len,
        &|_, _| false,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(super) fn wrap_input_text_with_images<'a>(
    input: &str,
    cursor_pos: usize,
    line_width: usize,
    num_str: &str,
    prompt_char: &'a str,
    caret_color: Color,
    prompt_len: usize,
    attached: &dyn Fn(&str, usize) -> bool,
) -> (Vec<Line<'a>>, usize, usize) {
    wrap_input_text_with_ghost(
        input,
        cursor_pos,
        line_width,
        num_str,
        prompt_char,
        caret_color,
        prompt_len,
        attached,
        None,
    )
}

/// The input followed by the live voice transcript, exactly as it is drawn.
pub(super) fn input_with_ghost<'a>(
    input: &'a str,
    ghost: Option<&str>,
) -> std::borrow::Cow<'a, str> {
    match ghost.filter(|text| !text.is_empty()) {
        Some(text) if input.is_empty() || input.ends_with(char::is_whitespace) => {
            format!("{input}{text}").into()
        }
        Some(text) => format!("{input} {text}").into(),
        None => input.into(),
    }
}

/// Like [`wrap_input_text_with_images`], with an optional live voice
/// transcript appended as ghost text. The ghost wraps with the input but is
/// never editable, so the cursor stays at its real position.
#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_input_text_with_ghost<'a>(
    input: &str,
    cursor_pos: usize,
    line_width: usize,
    num_str: &str,
    prompt_char: &'a str,
    caret_color: Color,
    prompt_len: usize,
    attached: &dyn Fn(&str, usize) -> bool,
    ghost: Option<(&str, Style)>,
) -> (Vec<Line<'a>>, usize, usize) {
    let ghost_start = input.chars().count();
    let ghost_style = ghost.map(|(_, style)| style);
    let combined = input_with_ghost(input, ghost.map(|(text, _)| text));
    let input = &*combined;
    let attachment_ranges: Vec<_> = crate::tui::attachment::MARKER
        .captures_iter(input)
        .filter_map(|captures| {
            let tag = captures.get(0)?;
            let char_start = input[..tag.start()].chars().count();
            let present = captures[2]
                .parse::<usize>()
                .is_ok_and(|n| attached(&captures[1], n));
            Some((char_start..char_start + tag.len(), present))
        })
        .collect();
    let cursor_char_pos = crate::tui::core::byte_offset_to_char_index(input, cursor_pos);
    let wrapped_segments = wrap_input_segments(input, line_width);
    let mut lines: Vec<Line> = Vec::new();
    let mut cursor_line = 0;
    let mut cursor_col = 0;
    let mut found_cursor = false;

    for (idx, segment) in wrapped_segments.iter().enumerate() {
        if !found_cursor
            && cursor_char_pos >= segment.start_char
            && cursor_char_pos <= segment.end_char
        {
            cursor_line = idx;
            cursor_col = cursor_col_for_segment(segment, cursor_char_pos);
            found_cursor = true;
        }

        let mut spans = if idx == 0 {
            let num_color = rainbow_prompt_color(0);
            vec![
                Span::styled(num_str.to_string(), Style::default().fg(num_color)),
                Span::styled(prompt_char.to_string(), Style::default().fg(caret_color)),
            ]
        } else {
            vec![Span::raw(" ".repeat(prompt_len))]
        };
        // Apply styling after wrapping, preserving cursor and click geometry
        // even when an attachment tag crosses a terminal row boundary.
        let mut text = String::new();
        let mut previous_style = Style::default();
        for (offset, ch) in segment.text.chars().enumerate() {
            let position = segment.start_char + offset;
            let style = if let Some(ghost_style) = ghost_style.filter(|_| position >= ghost_start) {
                ghost_style
            } else if let Some((_, present)) = attachment_ranges
                .iter()
                .find(|(range, _)| range.contains(&position))
            {
                let color = if *present {
                    rgb(102, 204, 221)
                } else {
                    rgb(255, 193, 7)
                };
                Style::default().fg(color).bold()
            } else {
                Style::default()
            };
            if style != previous_style && !text.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut text), previous_style));
            }
            previous_style = style;
            text.push(ch);
        }
        if !text.is_empty() {
            spans.push(Span::styled(text, previous_style));
        }
        lines.push(Line::from(spans));
    }

    if !found_cursor {
        cursor_line = wrapped_segments.len().saturating_sub(1);
        cursor_col = wrapped_segments
            .last()
            .map(|segment| segment.display_width)
            .unwrap_or(0);
    }

    (lines, cursor_line, cursor_col)
}
