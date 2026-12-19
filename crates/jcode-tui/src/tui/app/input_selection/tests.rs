// Purpose: Check repeat-click timing, word classification and logical line selection.
// Invariants: Cover cell jitter, Unicode punctuation and character boundaries at line ends.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input_selection/tests.rs
// └── crates/jcode-tui/src/tui/app/input_selection.rs
use super::*;
use std::time::{Duration, Instant};

fn at(ms: u64) -> Instant {
    // A fixed base keeps the arithmetic obvious.
    static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *BASE.get_or_init(Instant::now) + Duration::from_millis(ms)
}

#[test]
fn click_counter_counts_single_double_triple() {
    let mut clicks = ClickCounter::default();
    assert_eq!(clicks.register(at(0), 10, 5), 1);
    assert_eq!(clicks.register(at(150), 10, 5), 2);
    assert_eq!(clicks.register(at(300), 10, 5), 3);
    // A fourth rapid click starts a new sequence.
    assert_eq!(clicks.register(at(450), 10, 5), 1);
}

#[test]
fn click_counter_tolerates_one_cell_of_jitter() {
    let mut clicks = ClickCounter::default();
    assert_eq!(clicks.register(at(0), 10, 5), 1);
    assert_eq!(clicks.register(at(100), 11, 5), 2);
    assert_eq!(clicks.register(at(200), 10, 6), 3);
}

#[test]
fn click_counter_resets_after_timeout() {
    let mut clicks = ClickCounter::default();
    assert_eq!(clicks.register(at(0), 10, 5), 1);
    assert_eq!(clicks.register(at(401), 10, 5), 1);
    assert_eq!(clicks.register(at(500), 10, 5), 2);
}

#[test]
fn click_counter_resets_when_pointer_moves_away() {
    let mut clicks = ClickCounter::default();
    assert_eq!(clicks.register(at(0), 10, 5), 1);
    assert_eq!(clicks.register(at(100), 13, 5), 1);
    assert_eq!(clicks.register(at(200), 13, 5), 2);
    assert_eq!(clicks.register(at(300), 13, 8), 1);
}

#[test]
fn word_range_selects_word_under_byte() {
    let text = "hello big world";
    assert_eq!(word_range_at(text, 6), Some((6, 9)));
    assert_eq!(word_range_at(text, 8), Some((6, 9)));
    assert_eq!(word_range_at(text, 0), Some((0, 5)));
    // End of text resolves to the last character's word.
    assert_eq!(word_range_at(text, text.len()), Some((10, 15)));
    assert_eq!(word_range_at("snake_case_1 x", 3), Some((0, 12)));
}

#[test]
fn word_range_on_whitespace_selects_the_whitespace_run() {
    assert_eq!(word_range_at("a   b", 2), Some((1, 4)));
    assert_eq!(word_range_at("", 0), None);
    // A click past the end of a line (caret on its newline) picks the
    // word before it, like native editors; a newline is never selected.
    assert_eq!(word_range_at("ab\ncd", 2), Some((0, 2)));
    assert_eq!(word_range_at("a\n\nb", 2), None);
}

#[test]
fn word_range_groups_punctuation_runs() {
    assert_eq!(word_range_at("foo::bar", 3), Some((3, 5)));
}

#[test]
fn word_range_respects_unicode_and_emoji_char_boundaries() {
    let text = "café naïve 🙂🙂 end";
    let cafe_end = "café".len();
    assert_eq!(word_range_at(text, 1), Some((0, cafe_end)));
    let naive_start = "café ".len();
    let naive_end = "café naïve".len();
    // Byte inside the multi-byte 'ï' snaps to its char.
    assert_eq!(
        word_range_at(text, naive_start + 3),
        Some((naive_start, naive_end))
    );
    let emoji_start = "café naïve ".len();
    let emoji_end = emoji_start + "🙂🙂".len();
    let (s, e) = word_range_at(text, emoji_start + 1).expect("emoji run");
    assert_eq!((s, e), (emoji_start, emoji_end));
    assert!(text.is_char_boundary(s) && text.is_char_boundary(e));
}

#[test]
fn line_range_selects_logical_line_without_newline() {
    let text = "first line\nsecond line\nthird";
    assert_eq!(line_range_at(text, 3), (0, 10));
    assert_eq!(line_range_at(text, 11), (11, 22));
    assert_eq!(line_range_at(text, 13), (11, 22));
    assert_eq!(line_range_at(text, text.len()), (23, 28));
    // Single-line input: the whole input.
    assert_eq!(line_range_at("héllo 🙂", 2), (0, "héllo 🙂".len()));
}
