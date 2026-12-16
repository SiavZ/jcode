// Purpose: Measure printable ASCII directly and account for visible text in terminal hyperlinks.
// Invariants: Use one cell per printable ASCII byte and retain Unicode width for non-ASCII text and malformed hyperlinks.
// Outbound module/file tree:
// vendor/ratatui-jcode/ratatui-core/src/fast.rs
// ├── external: alloc [test]
// ├── external: unicode_segmentation [test]
// ├── external: unicode_width [runtime]
// ├── vendor/ratatui-jcode/ratatui-core/src/buffer.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/layout.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/style.rs
// └── vendor/ratatui-jcode/ratatui-core/src/text.rs
// Inbound consuming file tree:
// vendor/ratatui-jcode/ratatui-core/src/fast.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/buffer/buffer.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/lib.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/terminal/terminal.rs
// ├── vendor/ratatui-jcode/ratatui-core/src/text/span.rs
// ├── vendor/ratatui-jcode/ratatui-widgets/src/paragraph.rs
// └── vendor/ratatui-jcode/ratatui-widgets/src/reflow.rs
//! ratatui-jcode: fast paths for the per-frame hot loops.
//!
//! Terminal transcripts are overwhelmingly printable ASCII. For such text every
//! byte is its own grapheme cluster with display width 1, so the full Unicode
//! segmentation and width tables can be skipped. Every helper falls back to the
//! exact upstream computation for anything outside printable ASCII.

use unicode_width::UnicodeWidthStr;

/// True when every byte is printable ASCII (0x20..=0x7E).
#[inline]
pub(crate) fn is_printable_ascii(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// Display width of `s`, identical to [`UnicodeWidthStr::width`].
#[inline]
pub fn str_width(s: &str) -> usize {
    if is_printable_ascii(s) {
        s.len()
    } else {
        s.width()
    }
}

/// Display width of a single cell symbol. Single printable ASCII bytes (the
/// common case) are width 1 without a table lookup.
#[inline]
pub(crate) fn symbol_width(s: &str) -> usize {
    let s = s
        .strip_prefix("\x1b]8;;")
        .and_then(|rest| rest.split_once("\x1b\\"))
        .filter(|(target, _)| {
            !target.is_empty()
                && !target
                    .chars()
                    .any(|ch| ch.is_control() || ch.is_whitespace())
        })
        .and_then(|(_, symbol)| symbol.strip_suffix("\x1b]8;;\x1b\\"))
        .filter(|symbol| !symbol.chars().any(char::is_control))
        .unwrap_or(s);
    match s.as_bytes() {
        [b] if (0x20..0x7f).contains(b) => 1,
        _ => s.width(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn matches_unicode_width() {
        for s in [
            "",
            " ",
            "abc",
            "a\tb",
            "\u{1b}[0m",
            "héllo",
            "日本",
            "👍🏽",
            "\u{200b}",
            "~!@#",
            "\n",
            "a\r\nb",
        ] {
            assert_eq!(str_width(s), s.width(), "{s:?}");
            assert_eq!(symbol_width(s), s.width(), "{s:?}");
        }
    }

    #[test]
    fn hyperlinks_measure_only_the_visible_grapheme() {
        for glyph in ["x", "界", "e\u{301}", "👨‍👩‍👧‍👦"] {
            let linked = format!("\x1b]8;;https://example.invalid\x1b\\{glyph}\x1b]8;;\x1b\\");
            assert_eq!(symbol_width(&linked), glyph.width());
        }
        for malformed in [
            "\x1b]8;;https://example.invalid\x1b\\x",
            "\x1b]8;;bad\x07target\x1b\\x\x1b]8;;\x1b\\",
        ] {
            assert_eq!(symbol_width(malformed), malformed.width());
        }
        let before = crate::buffer::Buffer::empty(crate::layout::Rect::new(0, 0, 4, 1));
        let mut linked = before.clone();
        linked[(0, 0)].set_symbol("\x1b]8;;https://first.invalid\x1b\\界\x1b]8;;\x1b\\");
        linked[(2, 0)].set_symbol("N");
        assert_eq!(
            before.diff(&linked).len(),
            2,
            "wide links must not hide their neighbour"
        );
        let mut replaced = linked.clone();
        replaced[(0, 0)].set_symbol("\x1b]8;;https://second.invalid\x1b\\界\x1b]8;;\x1b\\");
        assert_eq!(linked.diff(&replaced).len(), 1);
        replaced[(0, 0)].set_symbol("界");
        assert_eq!(linked.diff(&replaced).len(), 1);
    }
}

#[cfg(test)]
mod grapheme_parity {
    use alloc::vec::Vec;
    use unicode_segmentation::UnicodeSegmentation;

    use crate::style::Style;
    use crate::text::Span;

    #[test]
    fn ascii_fast_path_matches_upstream_segmentation() {
        for s in [
            "",
            "hello world",
            "a\tb",
            "x\ry",
            "fn main() {}",
            "héllo",
            "e\u{301}",
            "👍🏽 ok",
        ] {
            let span = Span::raw(s);
            let fast: Vec<&str> = span
                .styled_graphemes(Style::default())
                .map(|g| g.symbol)
                .collect();
            let upstream: Vec<&str> = s
                .graphemes(true)
                .filter(|g| !g.contains(char::is_control))
                .collect();
            assert_eq!(fast, upstream, "{s:?}");
        }
    }
}
