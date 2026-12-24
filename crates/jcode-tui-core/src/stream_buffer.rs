// Purpose: Release ordered text and reasoning chunks according to elapsed time and backlog.
// Invariants: Split on character boundaries, cap elapsed credit and emit reasoning closure only after preceding content.
// Outbound module/file tree:
// crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-core/src/stream_buffer/jitter.rs
// ├── crates/jcode-tui-core/src/stream_buffer/tests.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-core/src/stream_buffer.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-core/src/stream_buffer/tests.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/external_turns.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/events.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// └── crates/jcode-tui/src/tui/stream_buffer.rs
//! Semantic stream buffer - paces streaming text reveal at a smooth rate.
//!
//! Providers feed text deltas with wildly different cadences. OpenAI emits many
//! tiny token-level deltas (a few chars every ~10-15ms), which already looks
//! smooth. Anthropic coalesces `content_block_delta` events into larger chunks
//! that arrive in bursts with gaps (e.g. 20-40 chars every ~80-100ms). If we
//! reveal each burst the instant it arrives, the UI stair-steps: a clump of
//! text pops in, then nothing for several frames, then another clump.
//!
//! To make every provider look the same, this buffer decouples *arrival* from
//! *reveal*. Incoming content accumulates in an ordered backlog, and a
//! time-paced proportional controller drips it out: the reveal rate rises with
//! the backlog so we never fall far behind a fast model, yet a lone burst is
//! spread over several frames instead of dumped in one. The elapsed-time step
//! is clamped so an idle gap (connect latency, tool pauses) cannot bank budget
//! that would instantly dump the next burst.
//!
//! The backlog is *segment-aware*: reasoning text and normal answer text are
//! queued as ordered segments of one stream (plus zero-width
//! "close reasoning region" markers), so both kinds share the same smoothing
//! controller and reveal strictly in arrival order. Historically only answer
//! text was paced while reasoning deltas were appended raw, which made
//! reasoning pop in provider-sized clumps and forced ordering flushes that
//! defeated the answer-text pacing too.

use serde::Serialize;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Steady-state reveal rate (chars/sec) when the backlog is empty. This sets the
/// floor cadence and how the trailing characters of a burst drain out.
const BASE_REVEAL_CPS: f32 = 180.0;

/// Additional reveal rate per buffered character. The controller speeds up as the
/// backlog grows so we track fast models with bounded latency: at steady incoming
/// rate `R`, the backlog settles near `(R - BASE_REVEAL_CPS) / REVEAL_BACKLOG_GAIN`.
const REVEAL_BACKLOG_GAIN: f32 = 3.0;

/// Hard ceiling for paced output, in characters per second. The proportional
/// controller above may ask to catch up much faster when a provider delivers a
/// whole response in one burst. Without a ceiling, a 3k-character backlog at a
/// 50ms redraw cadence reveals more than 500 characters in one frame, which is
/// several terminal rows appearing at once. Capping by elapsed time (rather
/// than by a fixed chars-per-frame value) keeps 16ms and 50ms redraw loops at
/// the same visual rate while still draining a large burst in a few seconds.
const MAX_REVEAL_CPS: f32 = 960.0;

/// Maximum elapsed time credited to a single reveal step. Without this, a long
/// idle gap before the first/next burst would bank a huge budget and dump the
/// whole burst at once, reintroducing the choppiness we are trying to remove.
const MAX_REVEAL_STEP: Duration = Duration::from_millis(50);

mod jitter;
use jitter::JitterRecorder;
pub use jitter::{SeriesStats, StreamJitterProfile, StreamKind};

/// A revealed operation, in arrival order. Callers apply these to the UI:
/// `Text` appends answer text, `Reasoning` appends reasoning text, and
/// `CloseReasoning` ends the live reasoning region (exactly after the final
/// buffered reasoning character it followed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamOp {
    Text(String),
    Reasoning(String),
    CloseReasoning,
}

/// One queued backlog entry.
#[derive(Debug)]
enum QueuedOp {
    Chunk { kind: StreamKind, text: String },
    CloseReasoning,
}

/// Buffer that accumulates streaming content and reveals it at a smooth, paced
/// rate, preserving the arrival order of answer text, reasoning text, and
/// reasoning-region boundaries.
pub struct StreamBuffer {
    queue: VecDeque<QueuedOp>,
    /// Cached total chars across queued chunks (markers cost nothing).
    backlog_chars: usize,
    last_reveal: Instant,
    /// Fractional reveal budget carried between steps so slow rates still make
    /// progress instead of rounding down to zero forever.
    carry: f32,
    /// Independent hard-ceiling budget. Keeping this separate from `carry`
    /// prevents a large proportional-controller backlog from bypassing the
    /// wall-clock cap when many provider deltas arrive between redraw ticks.
    ceiling_carry: f32,
    /// Whether reasoning pushed through this buffer is still "open" (no close
    /// marker queued since the last reasoning chunk).
    reasoning_open: bool,
    base_cps: f32,
    backlog_gain: f32,
    max_step: Duration,
    /// Source of the current time. Wall clock unless a test replaces it.
    now: fn() -> Instant,
    jitter: JitterRecorder,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamBufferMemoryProfile {
    pub buffered_text_bytes: usize,
    pub base_reveal_cps: u32,
}

impl Default for StreamBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamBuffer {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            backlog_chars: 0,
            last_reveal: Instant::now(),
            carry: 0.0,
            ceiling_carry: 0.0,
            reasoning_open: false,
            base_cps: BASE_REVEAL_CPS,
            backlog_gain: REVEAL_BACKLOG_GAIN,
            max_step: MAX_REVEAL_STEP,
            now: Instant::now,
            jitter: JitterRecorder::default(),
        }
    }

    /// Replace the clock, so a test can pace reveals independently of how fast
    /// the machine draws frames.
    pub fn set_clock(&mut self, now: fn() -> Instant) {
        self.now = now;
        self.last_reveal = now();
    }

    /// Push answer text into the buffer, returning any paced ops ready to apply
    /// now. If a reasoning region is open in the backlog and this text contains
    /// non-whitespace, a `CloseReasoning` marker is queued first so the region
    /// closes (in order) before the answer text reveals.
    pub fn push_text(&mut self, text: &str) -> Vec<StreamOp> {
        if text.is_empty() {
            return self.reveal_now((self.now)());
        }
        if self.reasoning_open && !text.trim().is_empty() {
            self.queue.push_back(QueuedOp::CloseReasoning);
            self.reasoning_open = false;
        }
        self.push_chunk(StreamKind::Text, text);
        self.reveal_now((self.now)())
    }

    /// Push reasoning text into the buffer, returning any paced ops ready to
    /// apply now. Marks the reasoning region open until a close marker is queued.
    pub fn push_reasoning(&mut self, text: &str) -> Vec<StreamOp> {
        if text.is_empty() {
            return self.reveal_now((self.now)());
        }
        self.reasoning_open = true;
        self.push_chunk(StreamKind::Reasoning, text);
        self.reveal_now((self.now)())
    }

    /// Queue a reasoning-region close marker (no-op when no reasoning is open in
    /// the backlog), returning any paced ops ready to apply now. The marker
    /// reveals exactly after the final buffered reasoning character.
    pub fn push_close_reasoning(&mut self) -> Vec<StreamOp> {
        if self.reasoning_open {
            self.queue.push_back(QueuedOp::CloseReasoning);
            self.reasoning_open = false;
        }
        self.reveal_now((self.now)())
    }

    /// Force flush the entire backlog (call on message end, commit, or
    /// interrupt). Returns every remaining op in order.
    pub fn flush(&mut self) -> Vec<StreamOp> {
        self.carry = 0.0;
        self.ceiling_carry = 0.0;
        self.last_reveal = (self.now)();
        let ops = self.drain_ops(self.backlog_chars, true);
        debug_assert!(self.queue.is_empty());
        self.backlog_chars = 0;
        self.reasoning_open = false;
        ops
    }

    /// Reveal one paced frame worth of buffered content. Called from the
    /// periodic redraw tick so the backlog drains smoothly even when no new
    /// delta arrived this frame. Finalization paths should still call [`flush`]
    /// to avoid leaving content buffered at message boundaries.
    pub fn flush_smooth_frame(&mut self) -> Vec<StreamOp> {
        self.reveal_now((self.now)())
    }

    /// Check if the backlog is empty (no chunks and no markers).
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Clear the backlog without returning content.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.backlog_chars = 0;
        self.carry = 0.0;
        self.ceiling_carry = 0.0;
        self.reasoning_open = false;
        self.last_reveal = (self.now)();
    }

    pub fn debug_memory_profile(&self) -> StreamBufferMemoryProfile {
        let buffered_text_bytes = self
            .queue
            .iter()
            .map(|op| match op {
                QueuedOp::Chunk { text, .. } => text.len(),
                QueuedOp::CloseReasoning => 0,
            })
            .sum();
        StreamBufferMemoryProfile {
            buffered_text_bytes,
            base_reveal_cps: self.base_cps as u32,
        }
    }

    /// Arrival-vs-reveal smoothness statistics. See [`StreamJitterProfile`].
    pub fn jitter_profile(&self) -> StreamJitterProfile {
        self.jitter.profile()
    }

    /// Reset the jitter recorder (e.g. to measure one turn in isolation).
    pub fn reset_jitter(&mut self) {
        self.jitter = JitterRecorder::default();
    }

    /// Append a chunk, coalescing with the previous queue entry when it has the
    /// same kind so the queue stays short under token-level feeds.
    fn push_chunk(&mut self, kind: StreamKind, text: &str) {
        self.backlog_chars += text.chars().count();
        self.jitter.record_arrival(kind, text.chars().count());
        if let Some(QueuedOp::Chunk {
            kind: last_kind,
            text: last_text,
        }) = self.queue.back_mut()
            && *last_kind == kind
        {
            last_text.push_str(text);
            return;
        }
        self.queue.push_back(QueuedOp::Chunk {
            kind,
            text: text.to_string(),
        });
    }

    /// Proportional, time-paced reveal. Advances the budget by the (clamped)
    /// elapsed time times a backlog-scaled rate, then drains that many chars
    /// (and any zero-cost markers reached along the way).
    fn reveal_now(&mut self, now: Instant) -> Vec<StreamOp> {
        if self.backlog_chars == 0 {
            // No chunk backlog: reset so an idle gap cannot bank reveal budget.
            self.carry = 0.0;
            self.ceiling_carry = 0.0;
            self.last_reveal = now;
            // Any queued entries are markers only; emit them immediately.
            return self.drain_ops(0, true);
        }

        let dt = now
            .saturating_duration_since(self.last_reveal)
            .min(self.max_step)
            .as_secs_f32();
        self.last_reveal = now;

        let cps = self.base_cps + self.backlog_chars as f32 * self.backlog_gain;
        self.carry += dt * cps;
        self.ceiling_carry += dt * MAX_REVEAL_CPS;

        let controller_budget = self.carry.floor() as usize;
        let ceiling_budget = self.ceiling_carry.floor() as usize;
        let mut reveal = controller_budget.min(ceiling_budget);
        if reveal == 0 {
            // Budget hasn't reached a whole char yet; keep accumulating. Leading
            // markers (if any) still emit so region boundaries are not delayed.
            return self.drain_ops(0, false);
        }

        // The backlog-scaled controller is intentionally aggressive about
        // catching up, but it must never turn one provider burst into a visible
        // wall of text. Bound each step by the same wall-clock rate regardless
        // of redraw cadence: 16ms permits at most 16 chars, while the clamped
        // 50ms step permits at most 48. The independent token bucket also means
        // repeated push calls with near-zero elapsed time cannot mint one free
        // character each and exceed the wall-clock ceiling.
        reveal = reveal.min(self.backlog_chars);
        self.carry -= reveal as f32;
        self.ceiling_carry -= reveal as f32;
        self.drain_ops(reveal, false)
    }

    /// Drain up to `char_count` chunk characters from the front of the queue (on
    /// UTF-8 boundaries), emitting markers whenever they reach the front. When
    /// `drain_all_markers` is set, trailing markers behind the final drained
    /// chunk are emitted even if the char budget is exhausted (used by flush).
    fn drain_ops(&mut self, mut char_count: usize, drain_all_markers: bool) -> Vec<StreamOp> {
        let mut ops: Vec<StreamOp> = Vec::new();
        loop {
            match self.queue.front_mut() {
                None => break,
                Some(QueuedOp::CloseReasoning) => {
                    self.queue.pop_front();
                    ops.push(StreamOp::CloseReasoning);
                }
                Some(QueuedOp::Chunk { kind, text }) => {
                    if char_count == 0 {
                        if drain_all_markers {
                            // flush() always passes the full backlog as budget,
                            // so a chunk here means budget accounting drifted.
                            debug_assert!(false, "flush budget must cover the backlog");
                        }
                        break;
                    }
                    let kind = *kind;
                    let available = text.chars().count();
                    let take = char_count.min(available);
                    let chunk = if take == available {
                        let QueuedOp::Chunk { text, .. } = self.queue.pop_front().expect("front")
                        else {
                            unreachable!()
                        };
                        text
                    } else {
                        let end = text
                            .char_indices()
                            .nth(take)
                            .map(|(idx, _)| idx)
                            .unwrap_or(text.len());
                        let chunk = text[..end].to_string();
                        text.replace_range(..end, "");
                        chunk
                    };
                    char_count -= take;
                    self.backlog_chars = self.backlog_chars.saturating_sub(take);
                    self.jitter.record_reveal(kind, take);
                    match kind {
                        StreamKind::Text => ops.push(StreamOp::Text(chunk)),
                        StreamKind::Reasoning => ops.push(StreamOp::Reasoning(chunk)),
                    }
                }
            }
        }
        ops
    }
}

#[cfg(test)]
mod tests;
