// Purpose: Score free text, slash commands and reusable multiword queries and return highlight positions.
// Invariants: Require every query word to match within a token and preserve leading slash offsets in command highlights.
// Outbound module/file tree:
// crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-fuzzy/src/dp.rs
// ├── crates/jcode-fuzzy/src/search_scores.rs
// └── crates/jcode-fuzzy/src/tests.rs
// Inbound consuming file tree:
// crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-fuzzy/examples/bench.rs
// ├── crates/jcode-fuzzy/examples/bench_realistic.rs
// ├── crates/jcode-fuzzy/src/search_scores.rs
// ├── crates/jcode-fuzzy/src/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/fuzzy.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive/labels.rs
//! Small typo-resistant fuzzy matcher shared by jcode's terminal and desktop UIs.
//!
//! The matcher combines subsequence matching with a bounded number of
//! substitutions, adjacent transpositions, and extra typed characters. Exact,
//! consecutive, boundary, and prefix matches receive bonuses, so typo tolerance
//! does not displace stronger literal matches.
#![deny(unsafe_code)]

mod dp;
use dp::{
    Cell, EXACT, LITERAL, PositionSummary, PositionTracker, error_budget, floor_score, prefilter,
    run_dp, score_floor,
};
mod search_scores;
pub use search_scores::CachedWordScores;

/// Result of a successful fuzzy match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzyMatch {
    /// Higher scores are better.
    pub score: i32,
    /// Matched haystack character indices, sorted ascending. Substitutions and
    /// deleted pattern characters are intentionally not highlighted.
    pub positions: Vec<usize>,
}

fn fuzzy_match_impl<P: PositionTracker>(
    needle: &str,
    haystack: &str,
    anchor_first_true_match: bool,
    strip_leading_slash: bool,
    require_true_tail: bool,
) -> Option<(i32, P, usize)> {
    let (hay_offset, hay_src) = if strip_leading_slash {
        match haystack.strip_prefix('/') {
            Some(rest) => (1usize, rest),
            None => (0usize, haystack),
        }
    } else {
        (0usize, haystack)
    };
    let needle_src = if strip_leading_slash {
        needle.strip_prefix('/').unwrap_or(needle)
    } else {
        needle
    };

    let pat: Vec<char> = needle_src.chars().flat_map(char::to_lowercase).collect();

    if pat.iter().all(|c| c.is_whitespace()) {
        return Some((0, P::default(), hay_offset));
    }

    let meaningful = pat.iter().filter(|c| !c.is_whitespace()).count();
    let max_err = error_budget(meaningful);

    // Cheap length gate before lowercasing the haystack: every meaningful
    // pattern char beyond the error budget must consume a haystack char, and
    // a haystack's char count never exceeds its byte length (lowercasing only
    // expands). Skipping short tokens here avoids most DP work per keystroke.
    if hay_src.len() + (max_err as usize) < meaningful {
        return None;
    }

    let hay: Vec<char> = hay_src.chars().flat_map(char::to_lowercase).collect();
    if hay.is_empty() {
        return None;
    }

    let n = hay.len();
    if n + (max_err as usize) < meaningful {
        return None;
    }
    if !prefilter(&pat, &hay, max_err) {
        return None;
    }
    let mut row_prev2: Vec<Option<Cell<P>>> = Vec::new();
    let mut row_prev: Vec<Option<Cell<P>>> = Vec::new();
    let mut row_cur: Vec<Option<Cell<P>>> = Vec::new();
    let answer = run_dp(
        &pat,
        &hay,
        max_err,
        &mut row_prev2,
        &mut row_prev,
        &mut row_cur,
        require_true_tail,
    );

    let cell = answer?;
    if anchor_first_true_match && cell.positions.first_pos() != Some(0) {
        return None;
    }

    let exact = pat == hay;
    let score = cell.score + if exact { EXACT } else { 0 };
    if !exact && floor_score(score, cell.positions.first_pos()) < score_floor(meaningful) {
        return None;
    }
    let literal = !exact && !pat.is_empty() && hay.windows(pat.len()).any(|w| w == pat.as_slice());
    let score = score + if literal { LITERAL } else { 0 };
    Some((score, cell.positions, hay_offset))
}

fn fuzzy_match_full(
    needle: &str,
    haystack: &str,
    anchor_first_true_match: bool,
    strip_leading_slash: bool,
    require_true_tail: bool,
) -> Option<FuzzyMatch> {
    let (score, positions, hay_offset) = fuzzy_match_impl::<Vec<usize>>(
        needle,
        haystack,
        anchor_first_true_match,
        strip_leading_slash,
        require_true_tail,
    )?;
    Some(FuzzyMatch {
        score,
        positions: positions.into_iter().map(|p| p + hay_offset).collect(),
    })
}

fn fuzzy_score_only(
    needle: &str,
    haystack: &str,
    anchor_first_true_match: bool,
    strip_leading_slash: bool,
    require_true_tail: bool,
) -> Option<i32> {
    fuzzy_match_impl::<PositionSummary>(
        needle,
        haystack,
        anchor_first_true_match,
        strip_leading_slash,
        require_true_tail,
    )
    .map(|(score, _, _)| score)
}

/// Match free-form picker/search text. The match may begin at any word boundary
/// or interior position, with earlier and boundary-aligned matches scoring higher.
pub fn fuzzy_match(needle: &str, haystack: &str) -> Option<FuzzyMatch> {
    fuzzy_match_full(needle, haystack, false, false, false)
}

/// Return only the free-form fuzzy score.
pub fn fuzzy_score(needle: &str, haystack: &str) -> Option<i32> {
    fuzzy_score_only(needle, haystack, false, false, false)
}

/// Score search text composed of whitespace-separated metadata fields. Each
/// query word must match within one field, which prevents a weak match from
/// stitching characters across unrelated model, provider, and detail columns.
/// Multi-word query scores are the sum of the best per-word field scores, and
/// every word must match somewhere for the entry to match at all.
pub fn fuzzy_score_tokens(needle: &str, haystack: &str) -> Option<i32> {
    PreparedTokenQuery::new(needle).score(haystack)
}

/// Prose search allows nearby spelling errors, not arbitrary subsequences.
/// The latter are useful for command pickers but create accidental matches in
/// almost every sufficiently long transcript. Ignore surrounding punctuation,
/// then bound insertions, deletions, substitutions and adjacent transpositions.
pub fn search_word_is_close(needle: &str, word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    // Common short ASCII queries allow exactly one edit. Resolve that at
    // the first mismatch instead of allocating two vectors and filling a DP table.
    if (4..=8).contains(&needle.len()) && needle.is_ascii() && word.is_ascii() {
        let (a, b) = (needle.as_bytes(), word.as_bytes());
        if a.len().abs_diff(b.len()) > 1 {
            return false;
        }
        let i = a
            .iter()
            .zip(b)
            .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
            .count();
        if i == a.len().min(b.len()) {
            return true;
        }
        return match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Less => a[i..].eq_ignore_ascii_case(&b[i + 1..]),
            std::cmp::Ordering::Greater => a[i + 1..].eq_ignore_ascii_case(&b[i..]),
            std::cmp::Ordering::Equal => {
                a[i + 1..].eq_ignore_ascii_case(&b[i + 1..])
                    || (i + 1 < a.len()
                        && a[i].eq_ignore_ascii_case(&b[i + 1])
                        && a[i + 1].eq_ignore_ascii_case(&b[i])
                        && a[i + 2..].eq_ignore_ascii_case(&b[i + 2..]))
            }
        };
    }
    let pattern: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if pattern.len() < 4 || pattern.len() > 128 {
        return false;
    }
    let budget = usize::from(error_budget(pattern.len()));
    if word.len() > (pattern.len() + budget) * 4 {
        return false;
    }
    let candidate: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
    if candidate.len() > 128 || pattern.len().abs_diff(candidate.len()) > budget {
        return false;
    }
    let mut previous2 = [0usize; 129];
    let mut previous = std::array::from_fn::<_, 129, _>(|i| i);
    let mut current = [0usize; 129];
    for (i, &letter) in pattern.iter().enumerate() {
        current[0] = i + 1;
        for (j, &other) in candidate.iter().enumerate() {
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + usize::from(letter != other));
            if i > 0 && j > 0 && letter == candidate[j - 1] && pattern[i - 1] == other {
                current[j + 1] = current[j + 1].min(previous2[j - 1] + 1);
            }
        }
        std::mem::swap(&mut previous2, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    previous[candidate.len()] <= budget
}

/// A parsed multi-word query prepared once and scored against many entries.
///
/// Picker filters call the matcher once per entry per keystroke, so the
/// pattern lowercase/error-budget work and the DP scratch rows are prepared
/// here once and reused across every entry instead of being reallocated for
/// each token of each entry.
pub struct PreparedTokenQuery {
    words: Vec<PreparedWord>,
    scratch: std::cell::RefCell<ScoreScratch>,
}

#[test]
fn search_text_tolerates_typos_without_dropping_query_words() {
    assert!(PreparedTokenQuery::new("clodu todo").matches_search_text("cloud acceptance todo"));
    assert!(PreparedTokenQuery::new("cloud tood").matches_search_text("todo cloud"));
    assert!(!PreparedTokenQuery::new("clodu todo").matches_search_text("cloud acceptance"));
    assert!(!PreparedTokenQuery::new("api").matches_search_text("apt"));
    assert!(PreparedTokenQuery::new("café").matches_search_text("café deployment"));
}

#[test]
fn prose_search_rejects_scattered_letters_but_keeps_near_typos() {
    for word in ["basten", "bastem", "bastne", "bastens", "(BASTEN),"] {
        assert!(search_word_is_close("basten", word), "{word}");
    }
    for word in [
        "based",
        "standstill",
        "bookkeeping",
        "basement",
        "bastioned",
    ] {
        assert!(!search_word_is_close("basten", word), "{word}");
        assert!(
            !PreparedTokenQuery::new("basten").matches_search_text(word),
            "{word}"
        );
    }
    assert!(PreparedTokenQuery::new("conifg").matches_search_text("config"));
    assert!(PreparedTokenQuery::new("clodu").matches_search_text("cloud"));
    assert!(PreparedTokenQuery::new("café").matches_search_text("cafe"));
}

struct PreparedWord {
    chars: Vec<char>,
    meaningful: usize,
    max_err: u8,
    floor: i32,
}

#[derive(Default)]
struct ScoreScratch {
    hay: Vec<char>,
    row_prev2: Vec<Option<Cell<PositionSummary>>>,
    row_prev: Vec<Option<Cell<PositionSummary>>>,
    row_cur: Vec<Option<Cell<PositionSummary>>>,
}

impl PreparedTokenQuery {
    pub fn new(needle: &str) -> Self {
        let words = needle
            .split_whitespace()
            .map(|word| {
                let chars: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
                let meaningful = chars.iter().filter(|c| !c.is_whitespace()).count();
                PreparedWord {
                    max_err: error_budget(meaningful),
                    floor: score_floor(meaningful),
                    meaningful,
                    chars,
                }
            })
            .collect();
        Self {
            words,
            scratch: std::cell::RefCell::new(ScoreScratch::default()),
        }
    }

    /// Fast boolean search for lowercased text indexes. Short queries remain
    /// literal, while longer words tolerate typos within individual tokens.
    pub fn matches_search_text(&self, haystack: &str) -> bool {
        let mut scratch = self.scratch.borrow_mut();
        self.words.iter().all(|word| {
            let literal: String = word.chars.iter().collect();
            haystack.contains(&literal)
                || (word.meaningful >= 4
                    && word.chars.iter().all(|c| c.is_alphabetic())
                    && haystack.split_whitespace().any(|token| {
                        // Bound DP work for pasted URLs and minified data.
                        token.chars().count() <= 128
                            && search_word_is_close(&literal, token)
                            && score_prepared_word(word, token, &mut scratch).is_some()
                    }))
        })
    }

    /// Equivalent to [`fuzzy_score_tokens`] for this query.
    pub fn score(&self, haystack: &str) -> Option<i32> {
        if self.words.is_empty() {
            return Some(0);
        }
        let mut scratch = self.scratch.borrow_mut();
        let mut total = 0i32;
        for word in &self.words {
            let best = haystack
                .split_whitespace()
                .filter_map(|token| score_prepared_word(word, token, &mut scratch))
                .max()?;
            total = total.saturating_add(best);
        }
        Some(total)
    }
}

/// Score-only matcher equivalent to `fuzzy_score(word, token)` but with the
/// pattern pre-lowered and DP scratch buffers reused across calls.
fn score_prepared_word(
    word: &PreparedWord,
    token: &str,
    scratch: &mut ScoreScratch,
) -> Option<i32> {
    if word.meaningful == 0 {
        return Some(0);
    }
    // Byte length is an upper bound on char count; lowercasing only expands.
    if token.len() + (word.max_err as usize) < word.meaningful {
        return None;
    }

    scratch.hay.clear();
    scratch
        .hay
        .extend(token.chars().flat_map(char::to_lowercase));
    if scratch.hay.is_empty() {
        return None;
    }
    let n = scratch.hay.len();
    if n + (word.max_err as usize) < word.meaningful {
        return None;
    }
    if !prefilter(&word.chars, &scratch.hay, word.max_err) {
        return None;
    }

    let cell = run_dp(
        &word.chars,
        &scratch.hay,
        word.max_err,
        &mut scratch.row_prev2,
        &mut scratch.row_prev,
        &mut scratch.row_cur,
        false,
    )?;
    let exact = word.chars == scratch.hay;
    let score = cell.score + if exact { EXACT } else { 0 };
    if !exact && floor_score(score, cell.positions.first_pos()) < word.floor {
        return None;
    }
    // A literal occurrence of the word must outrank typo matches, otherwise
    // `neon` ties with `(none)` and real hits drown in near-miss noise.
    let literal = !exact
        && scratch
            .hay
            .windows(word.chars.len())
            .any(|w| w == word.chars.as_slice());
    Some(score + if literal { LITERAL } else { 0 })
}

/// Return matched positions for free-form picker highlighting.
pub fn fuzzy_match_positions(needle: &str, haystack: &str) -> Vec<usize> {
    fuzzy_match(needle, haystack)
        .map(|matched| matched.positions)
        .unwrap_or_default()
}

/// Return the union of positions matched by whitespace-separated query words.
///
/// Words are matched independently, just like [`fuzzy_score_tokens`], so the
/// returned highlights remain useful when query terms are typed out of order.
pub fn fuzzy_match_token_positions(needle: &str, haystack: &str) -> Vec<usize> {
    let mut positions: Vec<usize> = needle
        .split_whitespace()
        .flat_map(|word| fuzzy_match_positions(word, haystack))
        .collect();
    positions.sort_unstable();
    positions.dedup();
    positions
}

/// Match a slash command. A leading slash is ignored for scoring, and the first
/// true character match remains anchored to the command's first letter to keep
/// short slash suggestions precise.
pub fn command_fuzzy_match(needle: &str, haystack: &str) -> Option<FuzzyMatch> {
    fuzzy_match_full(needle, haystack, true, true, true)
}

/// Return only the slash-command fuzzy score.
pub fn command_fuzzy_score(needle: &str, haystack: &str) -> Option<i32> {
    fuzzy_score_only(needle, haystack, true, true, true)
}

/// Return matched positions for slash-command highlighting.
pub fn command_fuzzy_match_positions(needle: &str, haystack: &str) -> Vec<usize> {
    command_fuzzy_match(needle, haystack)
        .map(|matched| matched.positions)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
