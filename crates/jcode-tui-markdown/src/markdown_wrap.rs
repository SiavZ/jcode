// Purpose: Wrap styled words to display width and draw progress indicators.
// Invariants: Preserve indentation, whitespace styles and repeated prefixes when breaking long words.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_wrap.rs
// ├── crates/jcode-tui-markdown/src/balanced_wrap.rs
// ├── crates/jcode-tui-markdown/src/wrap_tokens.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/markdown_wrap.rs
// ├── crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// └── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
use jcode_tui_workspace::color_support::rgb;
use ratatui::prelude::*;
use unicode_width::UnicodeWidthChar;

pub fn wrap_line(
    line: Line<'static>,
    width: usize,
    repeated_gutter_prefix: impl Fn(&Line<'static>) -> Option<(Vec<Span<'static>>, usize)>,
) -> Vec<Line<'static>> {
    if width == 0 {
        return vec![line];
    }

    let alignment = line.alignment;

    let repeated_prefix = repeated_gutter_prefix(&line).and_then(|(prefix_spans, prefix_width)| {
        if prefix_width == 0 || prefix_width >= width {
            None
        } else {
            Some((prefix_spans, prefix_width))
        }
    });

    // A gutter-only source line is intentional spacing inside a quote/code
    // block, not an empty continuation produced by wrapping.
    if let Some((_, prefix_width)) = &repeated_prefix
        && line.width() <= *prefix_width
    {
        return vec![line];
    }

    let seed_repeated_prefix =
        |current_spans: &mut Vec<Span<'static>>, current_width: &mut usize, pending: &mut bool| {
            if *pending {
                if let Some((prefix_spans, prefix_width)) = &repeated_prefix {
                    current_spans.extend(prefix_spans.iter().cloned());
                    *current_width = *prefix_width;
                }
                *pending = false;
            }
        };

    if let Some(balanced) = wrap_line_balanced(&line, width) {
        return balanced;
    }

    let initial_prefix_width = repeated_prefix
        .as_ref()
        .map(|(_, prefix_width)| *prefix_width)
        .unwrap_or(0);

    // Tokenize the entire line into whitespace-delimited words (with their
    // trailing spaces) so that words are kept intact even when they span
    // multiple styled spans. Breaking only happens at whitespace, and words
    // wider than the available width are split character-by-character.
    let tokens = tokenize_wrap_words(&line.spans);

    let mut result: Vec<Line<'static>> = Vec::new();
    let mut current_spans: Vec<Span<'static>> = Vec::with_capacity(line.spans.len());
    let mut current_width = 0usize;
    let mut current_has_content = false;
    let mut pending_repeated_prefix = false;

    let flush_line = |result: &mut Vec<Line<'static>>,
                      current_spans: &mut Vec<Span<'static>>,
                      current_width: &mut usize,
                      current_has_content: &mut bool,
                      pending_repeated_prefix: &mut bool| {
        let mut new_line = Line::from(std::mem::take(current_spans));
        if let Some(align) = alignment {
            new_line = new_line.alignment(align);
        }
        result.push(new_line);
        *current_width = 0;
        *current_has_content = false;
        *pending_repeated_prefix = repeated_prefix.is_some();
    };

    for token in tokens {
        let token_width = token.word_width + token.space_width;

        // If the whole token (word + trailing spaces) does not fit on the
        // current line and the line already has content, wrap first so the
        // word starts on a fresh line (keeping it intact when possible).
        if current_width + token_width > width && current_has_content {
            flush_line(
                &mut result,
                &mut current_spans,
                &mut current_width,
                &mut current_has_content,
                &mut pending_repeated_prefix,
            );
        }

        if token.word_width > width {
            // Word is too wide to ever fit on one line: split by characters.
            let mut part = String::new();
            let mut part_width = 0usize;
            let mut part_style: Option<Style> = None;

            let flush_part = |current_spans: &mut Vec<Span<'static>>,
                              current_width: &mut usize,
                              current_has_content: &mut bool,
                              part: &mut String,
                              part_width: &mut usize,
                              part_style: &mut Option<Style>| {
                if !part.is_empty() {
                    let style = part_style.unwrap_or_default();
                    current_spans.push(Span::styled(std::mem::take(part), style));
                    let width_before = *current_width;
                    *current_width += *part_width;
                    if width_before + *part_width > initial_prefix_width {
                        *current_has_content = true;
                    }
                    *part_width = 0;
                    *part_style = None;
                }
            };

            for (c, style) in token.word_chars() {
                seed_repeated_prefix(
                    &mut current_spans,
                    &mut current_width,
                    &mut pending_repeated_prefix,
                );
                let char_width = c.width().unwrap_or(0);

                if current_width + part_width + char_width > width
                    && (current_width + part_width) > 0
                {
                    flush_part(
                        &mut current_spans,
                        &mut current_width,
                        &mut current_has_content,
                        &mut part,
                        &mut part_width,
                        &mut part_style,
                    );
                    if current_has_content {
                        flush_line(
                            &mut result,
                            &mut current_spans,
                            &mut current_width,
                            &mut current_has_content,
                            &mut pending_repeated_prefix,
                        );
                    }
                    seed_repeated_prefix(
                        &mut current_spans,
                        &mut current_width,
                        &mut pending_repeated_prefix,
                    );
                }

                if part_style != Some(style) {
                    flush_part(
                        &mut current_spans,
                        &mut current_width,
                        &mut current_has_content,
                        &mut part,
                        &mut part_width,
                        &mut part_style,
                    );
                    part_style = Some(style);
                }
                part.push(c);
                part_width += char_width;
            }

            flush_part(
                &mut current_spans,
                &mut current_width,
                &mut current_has_content,
                &mut part,
                &mut part_width,
                &mut part_style,
            );

            // Append trailing spaces (these may be trimmed at line end later).
            append_token_spaces(
                &token,
                &mut current_spans,
                &mut current_width,
                &mut current_has_content,
                initial_prefix_width,
            );
        } else {
            seed_repeated_prefix(
                &mut current_spans,
                &mut current_width,
                &mut pending_repeated_prefix,
            );
            for piece in &token.word {
                push_merged_span(&mut current_spans, &piece.text, piece.style);
            }
            let width_before = current_width;
            current_width += token.word_width;
            if width_before + token.word_width > initial_prefix_width {
                current_has_content = true;
            }
            append_token_spaces(
                &token,
                &mut current_spans,
                &mut current_width,
                &mut current_has_content,
                initial_prefix_width,
            );
        }
    }

    if !current_spans.is_empty() && current_has_content {
        let mut new_line = Line::from(current_spans);
        if let Some(align) = alignment {
            new_line = new_line.alignment(align);
        }
        result.push(new_line);
    }

    if result.is_empty() {
        let mut empty_line = Line::from("");
        if let Some(align) = alignment {
            empty_line = empty_line.alignment(align);
        }
        result.push(empty_line);
    }

    result
}

/// Tokenize line spans into whitespace-delimited words with their trailing
/// whitespace, preserving per-character styles. Unlike `tokenize_balanced_wrap`
/// this never bails out: it handles leading whitespace, runs of whitespace, and
/// tabs by treating any whitespace as a (non-breaking-within) trailing run on
/// the preceding word. A leading whitespace run becomes a token with an empty
/// word so indentation is preserved.
fn tokenize_wrap_words(spans: &[Span<'static>]) -> Vec<WrapToken> {
    let mut tokens: Vec<WrapToken> = Vec::new();
    let mut word: Vec<StyledPiece> = Vec::new();
    let mut spaces: Vec<StyledPiece> = Vec::new();
    let mut word_width = 0usize;
    let mut space_width = 0usize;
    let mut in_spaces = false;
    let mut have_token = false;

    for span in spans {
        let style = span.style;
        for ch in span.content.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if ch.is_whitespace() {
                in_spaces = true;
                have_token = true;
                push_piece_char(&mut spaces, ch, style);
                space_width += ch_width;
            } else {
                if in_spaces {
                    // A new word begins after whitespace: close the previous token.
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
                have_token = true;
                push_piece_char(&mut word, ch, style);
                word_width += ch_width;
            }
        }
    }

    if have_token {
        tokens.push(WrapToken {
            word,
            spaces,
            word_width,
            space_width,
        });
    }

    tokens
}

/// Append a token's trailing whitespace to the current line, accounting for
/// width and content tracking. Whitespace never counts as "content" so it can
/// be trimmed cleanly at line ends by downstream rendering.
fn append_token_spaces(
    token: &WrapToken,
    current_spans: &mut Vec<Span<'static>>,
    current_width: &mut usize,
    current_has_content: &mut bool,
    initial_prefix_width: usize,
) {
    if token.spaces.is_empty() {
        return;
    }
    for piece in &token.spaces {
        push_merged_span(current_spans, &piece.text, piece.style);
    }
    let width_before = *current_width;
    *current_width += token.space_width;
    // Spaces only mark content when they extend a line that already had a word
    // beyond the prefix (mirrors the previous chunk-based behaviour).
    if *current_has_content && width_before + token.space_width > initial_prefix_width {
        *current_has_content = true;
    }
}

#[path = "wrap_tokens.rs"]
mod tokens;
use tokens::*;

#[path = "balanced_wrap.rs"]
mod balanced;
use balanced::wrap_line_balanced;

pub fn wrap_lines(
    lines: Vec<Line<'static>>,
    width: usize,
    repeated_gutter_prefix: impl Fn(&Line<'static>) -> Option<(Vec<Span<'static>>, usize)> + Copy,
) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .flat_map(|line| wrap_line(line, width, repeated_gutter_prefix))
        .collect()
}

pub fn progress_bar(progress: f32, width: usize) -> String {
    let filled = (progress * width as f32) as usize;
    let empty = width.saturating_sub(filled);

    std::iter::repeat_n('█', filled)
        .chain(std::iter::repeat_n('░', empty))
        .collect()
}

pub fn progress_line(label: &str, progress: f32, width: usize) -> Line<'static> {
    let bar = progress_bar(progress, width.saturating_sub(label.len() + 3));
    let pct = (progress * 100.0) as u8;

    Line::from(vec![
        Span::styled(label.to_string(), Style::default().dim()),
        Span::raw(" "),
        Span::styled(bar, Style::default().fg(rgb(129, 199, 132))),
        Span::styled(format!(" {}%", pct), Style::default().dim()),
    ])
}
