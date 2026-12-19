// Purpose: Keep styled pieces, trailing whitespace and measured widths together during wrapping.
// Invariants: Merge adjacent equal styles without discarding style changes inside a word.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/wrap_tokens.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/wrap_tokens.rs
// ├── crates/jcode-tui-markdown/src/balanced_wrap.rs
// └── crates/jcode-tui-markdown/src/markdown_wrap.rs
use ratatui::prelude::*;

#[derive(Clone)]
pub(super) struct StyledPiece {
    pub(super) text: String,
    pub(super) style: Style,
}

#[derive(Clone)]
pub(super) struct WrapToken {
    pub(super) word: Vec<StyledPiece>,
    pub(super) spaces: Vec<StyledPiece>,
    pub(super) word_width: usize,
    pub(super) space_width: usize,
}

impl WrapToken {
    /// Iterate over the word's characters paired with their style, preserving
    /// per-piece styling so split words keep their original colors.
    pub(super) fn word_chars(&self) -> impl Iterator<Item = (char, Style)> + '_ {
        self.word
            .iter()
            .flat_map(|piece| piece.text.chars().map(move |c| (c, piece.style)))
    }
}

/// Append text, extending the previous span when its style matches. Wrapping
/// splits text into word and space tokens; emitting one span per token made
/// wrapped prose and diff rows cost ~56 bytes of span struct per word.
pub(super) fn push_merged_span(spans: &mut Vec<Span<'static>>, text: &str, style: Style) {
    if let Some(last) = spans.last_mut()
        && last.style == style
    {
        last.content.to_mut().push_str(text);
        return;
    }
    spans.push(Span::styled(text.to_string(), style));
}

pub(super) fn push_piece_char(pieces: &mut Vec<StyledPiece>, ch: char, style: Style) {
    if let Some(last) = pieces.last_mut()
        && last.style == style
    {
        last.text.push(ch);
        return;
    }
    pieces.push(StyledPiece {
        text: ch.to_string(),
        style,
    });
}
