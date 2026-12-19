// Purpose: Balance centered and right-aligned words over available terminal cells.
// Invariants: Decline unsupported whitespace and preserve styles when rebuilding the chosen breaks.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/balanced_wrap.rs
// ├── crates/jcode-tui-markdown/src/wrap_tokens.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/balanced_wrap.rs
// └── crates/jcode-tui-markdown/src/markdown_wrap.rs
use super::tokens::*;
use ratatui::prelude::*;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub(super) fn wrap_line_balanced(line: &Line<'static>, width: usize) -> Option<Vec<Line<'static>>> {
    let alignment = line.alignment?;
    if alignment == Alignment::Left {
        return None;
    }

    let flat_text: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    if UnicodeWidthStr::width(flat_text.as_str()) <= width || !flat_text.contains(' ') {
        return None;
    }
    if flat_text.starts_with(char::is_whitespace)
        || flat_text.ends_with(char::is_whitespace)
        || flat_text.contains("  ")
        || flat_text.contains('\t')
    {
        return None;
    }

    let tokens = tokenize_balanced_wrap(line)?;
    if tokens.len() < 3 || tokens.iter().any(|token| token.word_width > width) {
        return None;
    }

    let (breaks, line_count) = balanced_wrap_breaks(&tokens, width)?;
    if line_count <= 1 {
        return None;
    }

    let mut result = Vec::with_capacity(line_count);
    let mut start = 0usize;
    while start < tokens.len() {
        let end = breaks[start];
        if end <= start {
            return None;
        }
        let spans = build_balanced_line_spans(&tokens[start..end]);
        result.push(Line::from(spans).alignment(alignment));
        start = end;
    }
    Some(result)
}

fn tokenize_balanced_wrap(line: &Line<'static>) -> Option<Vec<WrapToken>> {
    let mut tokens = Vec::new();
    let mut word = Vec::new();
    let mut spaces = Vec::new();
    let mut word_width = 0usize;
    let mut space_width = 0usize;
    let mut seen_word_char = false;
    let mut in_spaces = false;

    for span in &line.spans {
        let style = span.style;
        for ch in span.content.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if ch.is_whitespace() {
                if !seen_word_char {
                    return None;
                }
                in_spaces = true;
                push_piece_char(&mut spaces, ch, style);
                space_width += ch_width;
            } else {
                if in_spaces {
                    tokens.push(WrapToken {
                        word: std::mem::take(&mut word),
                        spaces: std::mem::take(&mut spaces),
                        word_width,
                        space_width,
                    });
                    word_width = 0;
                    space_width = 0;
                    in_spaces = false;
                }
                seen_word_char = true;
                push_piece_char(&mut word, ch, style);
                word_width += ch_width;
            }
        }
    }

    if !seen_word_char || in_spaces {
        return None;
    }

    tokens.push(WrapToken {
        word,
        spaces,
        word_width,
        space_width,
    });
    Some(tokens)
}

fn balanced_wrap_breaks(tokens: &[WrapToken], width: usize) -> Option<(Vec<usize>, usize)> {
    let n = tokens.len();
    let mut dp = vec![usize::MAX; n + 1];
    let mut breaks = vec![0usize; n];
    let mut line_counts = vec![usize::MAX; n + 1];
    dp[n] = 0;
    line_counts[n] = 0;

    for start in (0..n).rev() {
        let mut line_width = 0usize;
        for end in start..n {
            if end == start {
                line_width = tokens[end].word_width;
            } else {
                line_width = line_width
                    .saturating_add(tokens[end - 1].space_width)
                    .saturating_add(tokens[end].word_width);
            }

            if line_width > width {
                break;
            }

            if dp[end + 1] == usize::MAX {
                continue;
            }

            let slack = width - line_width;
            let cost = slack.saturating_mul(slack).saturating_add(dp[end + 1]);
            let lines_used = 1usize.saturating_add(line_counts[end + 1]);

            let should_replace = cost < dp[start]
                || (cost == dp[start] && lines_used < line_counts[start])
                || (cost == dp[start]
                    && lines_used == line_counts[start]
                    && line_width < line_width_for_break(tokens, start, breaks[start]));

            if should_replace {
                dp[start] = cost;
                breaks[start] = end + 1;
                line_counts[start] = lines_used;
            }
        }
    }

    if dp[0] == usize::MAX {
        None
    } else {
        Some((breaks, line_counts[0]))
    }
}

fn line_width_for_break(tokens: &[WrapToken], start: usize, end: usize) -> usize {
    if end <= start {
        return usize::MAX;
    }
    let mut width = 0usize;
    for idx in start..end {
        if idx > start {
            width = width.saturating_add(tokens[idx - 1].space_width);
        }
        width = width.saturating_add(tokens[idx].word_width);
    }
    width
}

fn build_balanced_line_spans(tokens: &[WrapToken]) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    for (idx, token) in tokens.iter().enumerate() {
        for piece in &token.word {
            push_merged_span(&mut spans, &piece.text, piece.style);
        }
        if idx + 1 < tokens.len() {
            for piece in &token.spaces {
                push_merged_span(&mut spans, &piece.text, piece.style);
            }
        }
    }
    spans
}
