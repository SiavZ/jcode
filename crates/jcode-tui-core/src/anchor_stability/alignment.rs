// Purpose: Infer the dominant vertical motion and account for stationary, sliding, displaced and newly visible rows.
// Invariants: Only unique nonblank hashes vote for the shift. Ambiguous duplicates can match at the dominant offset.
// Outbound module/file tree:
// crates/jcode-tui-core/src/anchor_stability/alignment.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-core/src/anchor_stability/alignment.rs
// ├── crates/jcode-tui-core/src/anchor_stability.rs
// └── crates/jcode-tui-core/src/anchor_stability/tests.rs
use serde::Serialize;
use std::collections::HashMap;

/// Hash value used for a visually blank row. Blank rows are ignored for
/// alignment and change accounting (they carry no anchor information).
pub const BLANK_ROW_HASH: u64 = 0;

/// Maximum per-frame deviation from the dominant shift that still reads as
/// smooth motion. Collapse/expand animations move nearby content a row or two
/// per frame, which the eye tracks as a slide; anything farther is a jump.
const SLIDE_TOLERANCE: i32 = 2;

/// Per-frame alignment result between two consecutive frames.
#[derive(Debug, Clone, Default, Serialize)]
pub struct AnchorDiff {
    /// Winning vertical offset for surviving rows (negative = moved up).
    pub dominant_shift: i32,
    /// Non-blank rows that matched at the dominant shift.
    pub matched_rows: usize,
    /// Non-blank rows that matched at a *different* offset (repositioned).
    pub displaced_rows: usize,
    /// Rows that moved within [`SLIDE_TOLERANCE`] of the dominant shift:
    /// smooth animation motion (collapse/expand), tracked but not jarring.
    pub sliding_rows: usize,
    /// Rows that stayed at the same screen position while the dominant shift
    /// was nonzero: viewport-pinned UI (footers, status rows). Tracked
    /// separately because staying still is usually intentional, unlike
    /// `displaced_rows` which truly jumped.
    pub stationary_rows: usize,
    /// Non-blank rows newly visible this frame.
    pub appeared_rows: usize,
    /// Largest contiguous block of appeared rows.
    pub largest_appeared_block: usize,
    /// Non-blank rows from the previous frame no longer visible.
    pub removed_rows: usize,
    /// Rows present two frames ago, gone last frame, back this frame.
    pub blinked_rows: usize,
    /// True when the diff was skipped (resize, scroll, first frame).
    pub skipped: bool,
}

/// Map of hash -> row index for hashes appearing exactly once (non-blank).
pub(super) fn unique_nonblank_hashes(rows: &[u64]) -> HashMap<u64, usize> {
    let mut counts: HashMap<u64, (usize, usize)> = HashMap::new();
    for (idx, h) in rows.iter().enumerate() {
        if *h == BLANK_ROW_HASH {
            continue;
        }
        let entry = counts.entry(*h).or_insert((0, idx));
        entry.0 += 1;
    }
    counts
        .into_iter()
        .filter(|(_, (count, _))| *count == 1)
        .map(|(h, (_, idx))| (h, idx))
        .collect()
}

/// Align two row-hash frames: vote on the dominant vertical offset using rows
/// whose hash is unique in both frames, then classify every previous non-blank
/// row as matched (dominant offset), displaced (other offset), or removed, and
/// every new non-blank row as appeared.
pub(super) fn align_frames(prev: &[u64], cur: &[u64]) -> AnchorDiff {
    let prev_unique = unique_nonblank_hashes(prev);
    let cur_unique = unique_nonblank_hashes(cur);

    // Offset votes from rows unique in both frames.
    let mut votes: HashMap<i32, usize> = HashMap::new();
    for (h, prev_idx) in &prev_unique {
        if let Some(cur_idx) = cur_unique.get(h) {
            let offset = *cur_idx as i32 - *prev_idx as i32;
            *votes.entry(offset).or_insert(0) += 1;
        }
    }
    // Dominant offset: most votes, ties broken toward zero (no motion).
    let dominant_shift = votes
        .iter()
        .max_by_key(|(offset, count)| (**count, std::cmp::Reverse(offset.unsigned_abs())))
        .map(|(offset, _)| *offset)
        .unwrap_or(0);

    let mut diff = AnchorDiff {
        dominant_shift,
        ..Default::default()
    };

    // Classify previous rows. Rows with duplicate hashes are checked only
    // against the dominant offset (ambiguous matches must not count as
    // displacement).
    let mut matched_cur_rows = vec![false; cur.len()];
    for (prev_idx, h) in prev.iter().enumerate() {
        if *h == BLANK_ROW_HASH {
            continue;
        }
        let dominant_target = prev_idx as i32 + dominant_shift;
        let at_dominant = dominant_target >= 0
            && (dominant_target as usize) < cur.len()
            && cur[dominant_target as usize] == *h;
        if at_dominant {
            diff.matched_rows += 1;
            matched_cur_rows[dominant_target as usize] = true;
            continue;
        }
        // Unique-in-both rows found elsewhere are classified by how far they
        // moved relative to the dominant shift; everything else (changed
        // content, duplicates) counts as removed. Rows that stayed at the
        // *same screen position* while everything else shifted are
        // viewport-pinned UI (footers, status rows). Rows within
        // SLIDE_TOLERANCE of the dominant shift are smooth animation motion.
        // Only rows beyond that are true jumps (displaced).
        if prev_unique.contains_key(h)
            && let Some(cur_idx) = cur_unique.get(h)
        {
            let offset = *cur_idx as i32 - prev_idx as i32;
            if offset == 0 && dominant_shift != 0 {
                diff.stationary_rows += 1;
            } else if (offset - dominant_shift).abs() <= SLIDE_TOLERANCE {
                diff.sliding_rows += 1;
            } else {
                diff.displaced_rows += 1;
            }
            matched_cur_rows[*cur_idx] = true;
            continue;
        }
        diff.removed_rows += 1;
    }

    // Appeared rows and the largest contiguous appeared block.
    let mut run = 0usize;
    for (idx, h) in cur.iter().enumerate() {
        if *h != BLANK_ROW_HASH && !matched_cur_rows[idx] {
            diff.appeared_rows += 1;
            run += 1;
            diff.largest_appeared_block = diff.largest_appeared_block.max(run);
        } else {
            run = 0;
        }
    }

    diff
}
