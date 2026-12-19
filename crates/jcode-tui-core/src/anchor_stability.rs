// Purpose: Accumulate row motion, transient disappearance and reflow metrics across rendered frames.
// Invariants: Skip resize and scroll transitions when classifying changes and retain at most 256 recent events.
// Outbound module/file tree:
// crates/jcode-tui-core/src/anchor_stability.rs
// ├── crates/jcode-tui-core/src/anchor_stability/alignment.rs
// ├── crates/jcode-tui-core/src/anchor_stability/tests.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-core/src/anchor_stability.rs
// ├── crates/jcode-tui-core/src/anchor_stability/tests.rs
// └── crates/jcode-tui-core/src/lib.rs
//! Anchor-stability analysis for rendered transcript frames.
//!
//! Quantifies the most jarring kinds of visual motion in the chat transcript:
//! content that *repositions* relative to where it was anchored, content pushed
//! down by insertions above it, large blocks popping in within a single frame,
//! rows blinking out and back, and whole-screen reflows. Expected motion (user
//! scrolling, resizes, the uniform upward scroll while following the live
//! tail) is excluded so the report isolates surprises.
//!
//! The input is cheap: a per-row content hash of the messages area for each
//! rendered frame. Consecutive frames are aligned by voting on the vertical
//! offset of rows whose hash is unique in both frames (duplicate hashes, e.g.
//! blank or repeated lines, do not get to vote). The winning offset is the
//! "dominant shift"; rows that match at other offsets are *displaced* and rows
//! that vanished/appeared feed the pop/blink/reflow metrics.

use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

mod alignment;
pub use alignment::{AnchorDiff, BLANK_ROW_HASH};
use alignment::{align_frames, unique_nonblank_hashes};

/// Maximum jarring events retained in the report log.
const EVENT_LOG_CAP: usize = 256;

/// Appeared-block size at or above which a single-frame insertion is flagged
/// as a "big pop" (rows appearing at once feel sharp past a few lines).
const BIG_POP_ROWS: usize = 5;

/// Fraction of previously visible rows that must survive a frame for it not to
/// be considered a mass reflow.
const MASS_CHANGE_SURVIVOR_FRACTION: f64 = 0.5;

/// Minimum non-blank rows in the previous frame before mass-reflow checking is
/// meaningful.
const MASS_CHANGE_MIN_ROWS: usize = 8;

/// One captured frame of the transcript viewport.
#[derive(Debug, Clone)]
pub struct AnchorFrame {
    /// Content hash per visible row, top to bottom. [`BLANK_ROW_HASH`] = blank.
    pub rows: Vec<u64>,
    /// Viewport width in cells (width changes imply rewrap; diffs are skipped).
    pub width: u16,
    /// App scroll offset (changes imply user scrolling; diffs are skipped).
    pub scroll_offset: usize,
    /// Whether the view is following the live tail (auto-scroll).
    pub following_tail: bool,
    /// Capture time.
    pub at: Instant,
}

/// Classified jarring event kinds, ordered roughly by how disruptive they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JarringKind {
    /// Rows moved to a different position out of step with the dominant shift:
    /// content reordered relative to its anchor (e.g. a block jumping from the
    /// middle of the transcript back to the bottom).
    Reposition,
    /// The dominant shift was downward: something was inserted *above* the
    /// content the user was reading, pushing everything down.
    InsertionAbove,
    /// A large contiguous block of rows appeared in a single frame.
    BigPop,
    /// Rows disappeared for one frame and came back (flicker/blink).
    Blink,
    /// Most of the screen changed at once without a resize or scroll.
    MassReflow,
}

/// One logged jarring event.
#[derive(Debug, Clone, Serialize)]
pub struct JarringEvent {
    pub kind: JarringKind,
    /// Milliseconds since the recorder was created/reset.
    pub at_ms: u64,
    /// Rows involved (displaced rows, popped block size, blinked rows, ...).
    pub rows: usize,
    /// Dominant shift at the time (negative = content moved up).
    pub dominant_shift: i32,
}

/// Aggregated report across all observed frames.
#[derive(Debug, Clone, Serialize)]
pub struct AnchorStabilityReport {
    pub frames_observed: u64,
    pub frames_compared: u64,
    pub frames_skipped_scroll: u64,
    pub frames_skipped_resize: u64,
    /// Frames in which any row changed at all (activity level).
    pub frames_with_changes: u64,
    pub reposition_events: u64,
    pub reposition_rows_total: u64,
    /// Rows that stayed screen-pinned while content scrolled (footers, status
    /// rows). Expected UI behavior; tracked to confirm they are excluded from
    /// reposition events.
    pub stationary_rows_total: u64,
    /// Rows that slid within tolerance of the dominant shift (animations).
    pub sliding_rows_total: u64,
    pub insertion_above_events: u64,
    pub big_pop_events: u64,
    pub blink_events: u64,
    pub mass_reflow_events: u64,
    /// Appeared-rows-per-changed-frame statistics: how big insertions are.
    pub appeared_rows_mean: f64,
    pub appeared_rows_p95: usize,
    pub appeared_rows_max: usize,
    /// Largest single appeared block seen.
    pub largest_appeared_block: usize,
    /// Observation span in milliseconds.
    pub span_ms: u64,
    /// Jarring events per minute of observed span (0 when span is tiny).
    pub jarring_events_per_minute: f64,
    /// Most recent jarring events, oldest first.
    pub recent_events: Vec<JarringEvent>,
}

/// Streaming recorder: feed it one [`AnchorFrame`] per rendered frame.
pub struct AnchorStabilityRecorder {
    started: Instant,
    prev: Option<AnchorFrame>,
    /// Unique non-blank hashes of the frame before `prev` (for blink checks).
    prev_prev_hashes: Option<HashMap<u64, usize>>,
    frames_observed: u64,
    frames_compared: u64,
    frames_skipped_scroll: u64,
    frames_skipped_resize: u64,
    frames_with_changes: u64,
    reposition_events: u64,
    reposition_rows_total: u64,
    stationary_rows_total: u64,
    sliding_rows_total: u64,
    insertion_above_events: u64,
    big_pop_events: u64,
    blink_events: u64,
    mass_reflow_events: u64,
    appeared_sizes: Vec<usize>,
    largest_appeared_block: usize,
    events: VecDeque<JarringEvent>,
}

impl Default for AnchorStabilityRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl AnchorStabilityRecorder {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            prev: None,
            prev_prev_hashes: None,
            frames_observed: 0,
            frames_compared: 0,
            frames_skipped_scroll: 0,
            frames_skipped_resize: 0,
            frames_with_changes: 0,
            reposition_events: 0,
            reposition_rows_total: 0,
            stationary_rows_total: 0,
            sliding_rows_total: 0,
            insertion_above_events: 0,
            big_pop_events: 0,
            blink_events: 0,
            mass_reflow_events: 0,
            appeared_sizes: Vec::new(),
            largest_appeared_block: 0,
            events: VecDeque::new(),
        }
    }

    /// Observe the next rendered frame. Returns the diff against the previous
    /// frame when one was comparable.
    pub fn observe(&mut self, frame: AnchorFrame) -> Option<AnchorDiff> {
        self.frames_observed += 1;
        let prev = match self.prev.take() {
            Some(prev) => prev,
            None => {
                self.prev = Some(frame);
                return None;
            }
        };

        // Expected-motion exclusions: resizes rewrap everything; scrolls move
        // everything deliberately. Track them but do not classify them.
        let mut diff = AnchorDiff::default();
        let comparable = if frame.width != prev.width {
            self.frames_skipped_resize += 1;
            false
        } else if frame.scroll_offset != prev.scroll_offset {
            self.frames_skipped_scroll += 1;
            false
        } else {
            true
        };

        if !comparable {
            diff.skipped = true;
            self.prev_prev_hashes = Some(unique_nonblank_hashes(&prev.rows));
            self.prev = Some(frame);
            return Some(diff);
        }

        self.frames_compared += 1;
        diff = align_frames(&prev.rows, &frame.rows);

        let changed = diff.appeared_rows > 0
            || diff.removed_rows > 0
            || diff.displaced_rows > 0
            || diff.dominant_shift != 0;
        if changed {
            self.frames_with_changes += 1;
        }

        let at_ms = self.started.elapsed().as_millis() as u64;

        // Blink: rows present two frames ago, missing last frame, back now.
        if let Some(pp) = &self.prev_prev_hashes {
            let prev_unique = unique_nonblank_hashes(&prev.rows);
            let cur_unique = unique_nonblank_hashes(&frame.rows);
            let blinked = cur_unique
                .keys()
                .filter(|h| pp.contains_key(*h) && !prev_unique.contains_key(*h))
                .count();
            diff.blinked_rows = blinked;
            if blinked > 0 {
                self.blink_events += 1;
                self.push_event(JarringEvent {
                    kind: JarringKind::Blink,
                    at_ms,
                    rows: blinked,
                    dominant_shift: diff.dominant_shift,
                });
            }
        }

        if diff.displaced_rows > 0 {
            self.reposition_events += 1;
            self.reposition_rows_total += diff.displaced_rows as u64;
            self.push_event(JarringEvent {
                kind: JarringKind::Reposition,
                at_ms,
                rows: diff.displaced_rows,
                dominant_shift: diff.dominant_shift,
            });
        }
        self.stationary_rows_total += diff.stationary_rows as u64;
        self.sliding_rows_total += diff.sliding_rows as u64;

        if diff.dominant_shift > 0 && diff.matched_rows > 0 {
            self.insertion_above_events += 1;
            self.push_event(JarringEvent {
                kind: JarringKind::InsertionAbove,
                at_ms,
                rows: diff.dominant_shift.unsigned_abs() as usize,
                dominant_shift: diff.dominant_shift,
            });
        }

        if diff.appeared_rows > 0 {
            self.appeared_sizes.push(diff.appeared_rows);
            self.largest_appeared_block =
                self.largest_appeared_block.max(diff.largest_appeared_block);
            if diff.largest_appeared_block >= BIG_POP_ROWS {
                self.big_pop_events += 1;
                self.push_event(JarringEvent {
                    kind: JarringKind::BigPop,
                    at_ms,
                    rows: diff.largest_appeared_block,
                    dominant_shift: diff.dominant_shift,
                });
            }
        }

        let prev_nonblank = prev.rows.iter().filter(|h| **h != BLANK_ROW_HASH).count();
        if prev_nonblank >= MASS_CHANGE_MIN_ROWS {
            let survivors = diff.matched_rows + diff.displaced_rows;
            if (survivors as f64) < (prev_nonblank as f64) * MASS_CHANGE_SURVIVOR_FRACTION {
                self.mass_reflow_events += 1;
                self.push_event(JarringEvent {
                    kind: JarringKind::MassReflow,
                    at_ms,
                    rows: prev_nonblank - survivors,
                    dominant_shift: diff.dominant_shift,
                });
            }
        }

        self.prev_prev_hashes = Some(unique_nonblank_hashes(&prev.rows));
        self.prev = Some(frame);
        Some(diff)
    }

    fn push_event(&mut self, event: JarringEvent) {
        if self.events.len() >= EVENT_LOG_CAP {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    pub fn report(&self) -> AnchorStabilityReport {
        let span_ms = self.started.elapsed().as_millis() as u64;
        let jarring_total = self.reposition_events
            + self.insertion_above_events
            + self.big_pop_events
            + self.blink_events
            + self.mass_reflow_events;
        let per_minute = if span_ms >= 1_000 {
            jarring_total as f64 / (span_ms as f64 / 60_000.0)
        } else {
            0.0
        };
        let mut sorted = self.appeared_sizes.clone();
        sorted.sort_unstable();
        let p95 = if sorted.is_empty() {
            0
        } else {
            sorted[((sorted.len() as f64 - 1.0) * 0.95).round() as usize]
        };
        AnchorStabilityReport {
            frames_observed: self.frames_observed,
            frames_compared: self.frames_compared,
            frames_skipped_scroll: self.frames_skipped_scroll,
            frames_skipped_resize: self.frames_skipped_resize,
            frames_with_changes: self.frames_with_changes,
            reposition_events: self.reposition_events,
            reposition_rows_total: self.reposition_rows_total,
            stationary_rows_total: self.stationary_rows_total,
            sliding_rows_total: self.sliding_rows_total,
            insertion_above_events: self.insertion_above_events,
            big_pop_events: self.big_pop_events,
            blink_events: self.blink_events,
            mass_reflow_events: self.mass_reflow_events,
            appeared_rows_mean: if self.appeared_sizes.is_empty() {
                0.0
            } else {
                self.appeared_sizes.iter().sum::<usize>() as f64 / self.appeared_sizes.len() as f64
            },
            appeared_rows_p95: p95,
            appeared_rows_max: sorted.last().copied().unwrap_or(0),
            largest_appeared_block: self.largest_appeared_block,
            span_ms,
            jarring_events_per_minute: per_minute,
            recent_events: self.events.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests;
