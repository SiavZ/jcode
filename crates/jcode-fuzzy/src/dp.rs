// Purpose: Score lowered patterns with bounded edits and interchangeable position trackers.
// Invariants: Keep tie breaking consistent between score and highlight modes and remove the leading gap penalty from the quality floor.
// Outbound module/file tree:
// crates/jcode-fuzzy/src/dp.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-fuzzy/src/dp.rs
// └── crates/jcode-fuzzy/src/lib.rs
fn is_boundary(c: char) -> bool {
    matches!(c, '/' | '-' | '_' | ' ' | '.' | ':')
}

const MATCH: i32 = 16;
const CONSECUTIVE: i32 = 8;
const BOUNDARY: i32 = 9;
const FIRST: i32 = 12;
const GAP: i32 = -3;
const LEADING_GAP: i32 = -3;
const SUBSTITUTION: i32 = -10;
const DELETION: i32 = -12;
const TRANSPOSITION: i32 = 2 * MATCH - 22;
pub(super) const EXACT: i32 = 32;
pub(super) const LITERAL: i32 = 24;

/// Storage strategy for matched haystack positions inside the DP table.
///
/// Score-only callers (`fuzzy_score`, `fuzzy_score_tokens`) run the matcher
/// once per entry per keystroke in picker filters, so they use the allocation
/// free [`PositionSummary`] tracker. Highlighting callers use `Vec<usize>`.
/// Both trackers produce identical scores because tie-breaking only inspects
/// the match count and the anchor check only inspects the first position.
pub(super) trait PositionTracker: Clone + Default {
    fn push_pos(&mut self, pos: usize);
    fn pos_count(&self) -> usize;
    fn first_pos(&self) -> Option<usize>;
}

impl PositionTracker for Vec<usize> {
    fn push_pos(&mut self, pos: usize) {
        self.push(pos);
    }
    fn pos_count(&self) -> usize {
        self.len()
    }
    fn first_pos(&self) -> Option<usize> {
        self.first().copied()
    }
}

/// Allocation-free tracker keeping only what scoring needs: the number of
/// true matches (tie-breaking) and the first matched index (anchoring).
#[derive(Clone, Copy, Default)]
pub(super) struct PositionSummary {
    count: u32,
    first: Option<usize>,
}

impl PositionTracker for PositionSummary {
    fn push_pos(&mut self, pos: usize) {
        if self.first.is_none() {
            self.first = Some(pos);
        }
        self.count += 1;
    }
    fn pos_count(&self) -> usize {
        self.count as usize
    }
    fn first_pos(&self) -> Option<usize> {
        self.first
    }
}

#[derive(Clone)]
pub(super) struct Cell<P: PositionTracker> {
    pub(super) score: i32,
    errors: u8,
    last: i32,
    tail_true: bool,
    pub(super) positions: P,
}

fn keep_best<P: PositionTracker>(slot: &mut Option<Cell<P>>, candidate: Cell<P>) {
    let replace = match slot {
        None => true,
        Some(existing) => {
            candidate.score > existing.score
                || (candidate.score == existing.score && candidate.errors < existing.errors)
                || (candidate.score == existing.score
                    && candidate.errors == existing.errors
                    && candidate.positions.pos_count() > existing.positions.pos_count())
        }
    };
    if replace {
        *slot = Some(candidate);
    }
}

pub(super) fn error_budget(meaningful_len: usize) -> u8 {
    match meaningful_len {
        0..=2 => 0,
        3..=8 => 1,
        _ => 2,
    }
}

/// Minimum acceptable score for a match, scaled by pattern length. Weak,
/// scattered matches (long gaps, mostly substitutions/deletions) fall below
/// this floor and are discarded instead of cluttering picker results.
pub(super) fn score_floor(meaningful_len: usize) -> i32 {
    // A clean boundary-anchored match earns at least MATCH per char plus
    // bonuses. The floor is compared against a position-independent quality
    // score (see [`floor_score`]), so it can demand most of the plain per-char
    // MATCH total: typo and acronym matches clear it, while noise stitched
    // across a token with long interior gaps does not.
    (meaningful_len as i32) * MATCH * 15 / 20
}

/// Score used for the [`score_floor`] rejection test. Skipping haystack
/// characters before the first match is penalized in the ranking score so
/// earlier matches sort first, but that positional penalty must not decide
/// whether an entry matches at all: otherwise a short query matching late in a
/// long token (`5` in `claude-opus-4.5`) is rejected outright. Adding the
/// leading penalty back makes the floor depend only on match quality.
pub(super) fn floor_score(score: i32, first_pos: Option<usize>) -> i32 {
    let skipped = first_pos.unwrap_or(0) as i32;
    score.saturating_sub(skipped.saturating_mul(LEADING_GAP))
}

/// Cheap rejection test: every pattern char (up to the error budget) must be
/// present in the haystack at all. This avoids running the DP for the vast
/// majority of non-matching entries.
pub(super) fn prefilter(pat: &[char], hay: &[char], max_err: u8) -> bool {
    // Stage 1: ASCII presence bitmask. This ignores multiplicity (a pattern
    // with repeated chars can pass with a single haystack occurrence), so it
    // is a strictly weaker test than the counting stage below, but it rejects
    // most non-matching entries without touching a 128-slot count table.
    let mut hay_mask = 0u128;
    let mut hay_has_non_ascii = false;
    for &c in hay {
        let idx = c as usize;
        if idx < 128 {
            hay_mask |= 1u128 << idx;
        } else {
            hay_has_non_ascii = true;
        }
    }
    let mut missing = 0u8;
    for &c in pat {
        if c.is_whitespace() {
            continue;
        }
        let idx = c as usize;
        let maybe_present = if idx < 128 {
            hay_mask & (1u128 << idx) != 0
        } else {
            hay_has_non_ascii
        };
        if !maybe_present {
            missing += 1;
            if missing > max_err {
                return false;
            }
        }
    }

    // Stage 2: multiplicity-aware counting for candidates that passed.
    let mut ascii = [0u16; 128];
    let mut other: Vec<char> = Vec::new();
    for &c in hay {
        let idx = c as usize;
        if idx < 128 {
            ascii[idx] += 1;
        } else {
            other.push(c);
        }
    }
    let mut missing = 0u8;
    for &c in pat {
        if c.is_whitespace() {
            continue;
        }
        let present = {
            let idx = c as usize;
            if idx < 128 {
                if ascii[idx] > 0 {
                    ascii[idx] -= 1;
                    true
                } else {
                    false
                }
            } else if let Some(pos) = other.iter().position(|&h| h == c) {
                other.swap_remove(pos);
                true
            } else {
                false
            }
        };
        if !present {
            missing += 1;
            if missing > max_err {
                return false;
            }
        }
    }
    true
}

/// Core DP over pre-lowered pattern/haystack chars. Rows are caller-provided
/// so hot per-keystroke callers can reuse their allocations; they are resized
/// and cleared here. Returns the best final-row cell honoring
/// `require_true_tail`.
pub(super) fn run_dp<P: PositionTracker>(
    pat: &[char],
    hay: &[char],
    max_err: u8,
    row_prev2: &mut Vec<Option<Cell<P>>>,
    row_prev: &mut Vec<Option<Cell<P>>>,
    row_cur: &mut Vec<Option<Cell<P>>>,
    require_true_tail: bool,
) -> Option<Cell<P>> {
    let m = pat.len();
    let n = hay.len();
    row_prev2.clear();
    row_prev.clear();
    row_cur.clear();
    row_prev2.resize(n + 1, None);
    row_prev.resize(n + 1, None);
    row_cur.resize(n + 1, None);
    row_prev[0] = Some(Cell {
        score: 0,
        errors: 0,
        last: -1,
        tail_true: true,
        positions: P::default(),
    });
    for j in 1..=n {
        if let Some(prev) = row_prev[j - 1].clone() {
            row_prev[j] = Some(Cell {
                score: prev.score + LEADING_GAP,
                errors: prev.errors,
                last: prev.last,
                tail_true: prev.tail_true,
                positions: prev.positions,
            });
        }
    }

    for i in 1..=m {
        for cell in row_cur.iter_mut() {
            *cell = None;
        }
        for j in 0..=n {
            let mut best = None;

            if j >= 1
                && let Some(prev) = row_cur[j - 1].clone()
            {
                keep_best(
                    &mut best,
                    Cell {
                        score: prev.score + GAP,
                        errors: prev.errors,
                        last: prev.last,
                        tail_true: prev.tail_true,
                        positions: prev.positions,
                    },
                );
            }

            if j >= 1
                && let Some(prev) = row_prev[j - 1].clone()
            {
                let pos = j - 1;
                if pat[i - 1] == hay[pos] {
                    let mut score = prev.score + MATCH;
                    if prev.last == pos as i32 - 1 {
                        score += CONSECUTIVE;
                    }
                    if pos == 0 || is_boundary(hay[pos - 1]) {
                        score += BOUNDARY;
                    }
                    if i == 1 && pos == 0 {
                        score += FIRST;
                    }
                    let mut positions = prev.positions.clone();
                    positions.push_pos(pos);
                    keep_best(
                        &mut best,
                        Cell {
                            score,
                            errors: prev.errors,
                            last: pos as i32,
                            tail_true: true,
                            positions,
                        },
                    );
                } else if prev.errors < max_err
                    && !pat[i - 1].is_whitespace()
                    && !hay[pos].is_whitespace()
                {
                    keep_best(
                        &mut best,
                        Cell {
                            score: prev.score + SUBSTITUTION,
                            errors: prev.errors + 1,
                            last: pos as i32,
                            tail_true: false,
                            positions: prev.positions,
                        },
                    );
                }
            }

            if !pat[i - 1].is_whitespace()
                && let Some(prev) = row_prev[j].clone()
                && prev.errors < max_err
            {
                keep_best(
                    &mut best,
                    Cell {
                        score: prev.score + DELETION,
                        errors: prev.errors + 1,
                        last: prev.last,
                        tail_true: false,
                        positions: prev.positions,
                    },
                );
            }

            if i >= 2
                && j >= 2
                && pat[i - 1] == hay[j - 2]
                && pat[i - 2] == hay[j - 1]
                && pat[i - 1] != pat[i - 2]
                && !pat[i - 1].is_whitespace()
                && !pat[i - 2].is_whitespace()
                && let Some(prev) = row_prev2[j - 2].clone()
                && prev.errors < max_err
            {
                let first = j - 2;
                let mut score = prev.score + TRANSPOSITION;
                if first == 0 || is_boundary(hay[first - 1]) {
                    score += BOUNDARY;
                }
                let mut positions = prev.positions.clone();
                positions.push_pos(first);
                positions.push_pos(j - 1);
                keep_best(
                    &mut best,
                    Cell {
                        score,
                        errors: prev.errors + 1,
                        last: (j - 1) as i32,
                        tail_true: true,
                        positions,
                    },
                );
            }

            row_cur[j] = best;
        }
        std::mem::swap(row_prev2, row_prev);
        std::mem::swap(row_prev, row_cur);
    }

    let mut answer = None;
    for row in row_prev.iter() {
        if let Some(cell) = row.clone()
            && (!require_true_tail || cell.tail_true)
        {
            keep_best(&mut answer, cell);
        }
    }
    answer
}
