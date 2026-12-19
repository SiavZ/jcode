// Purpose: Simulate bursts, steady feeds and frame cadences to check reveal speed and jitter.
// Invariants: Preserve Unicode text, reasoning order and close markers while bounding reveal credit after idle periods.
// Outbound module/file tree:
// crates/jcode-tui-core/src/stream_buffer/tests.rs
// ├── crates/jcode-tui-core/src/stream_buffer.rs
// └── crates/jcode-tui-core/src/stream_buffer/jitter.rs
use super::*;

/// Sum chars of text+reasoning chunks in a batch of ops.
fn op_chars(ops: &[StreamOp]) -> usize {
    ops.iter()
        .map(|op| match op {
            StreamOp::Text(t) | StreamOp::Reasoning(t) => t.chars().count(),
            StreamOp::CloseReasoning => 0,
        })
        .sum()
}

/// Drain the buffer to empty using fixed-cadence redraw frames, returning the
/// per-frame reveal sizes (in chars).
fn drain_frames(buf: &mut StreamBuffer, start: Instant, frame: Duration) -> Vec<usize> {
    let mut sizes = Vec::new();
    let mut t = start;
    let mut guard = 0;
    while !buf.is_empty() {
        t += frame;
        let ops = buf.reveal_now(t);
        let chars = op_chars(&ops);
        if chars > 0 {
            sizes.push(chars);
        }
        guard += 1;
        assert!(guard < 100_000, "drain did not converge");
    }
    sizes
}

/// Concatenate ops into a flat (kind, text) trace for ordering assertions,
/// merging adjacent same-kind chunks.
fn flatten(ops: impl IntoIterator<Item = StreamOp>) -> Vec<(char, String)> {
    let mut out: Vec<(char, String)> = Vec::new();
    for op in ops {
        let (tag, text) = match op {
            StreamOp::Text(t) => ('t', t),
            StreamOp::Reasoning(t) => ('r', t),
            StreamOp::CloseReasoning => ('c', String::new()),
        };
        if tag != 'c'
            && let Some((last_tag, last_text)) = out.last_mut()
            && *last_tag == tag
        {
            last_text.push_str(&text);
            continue;
        }
        out.push((tag, text));
    }
    out
}

#[test]
fn flush_drains_everything() {
    let mut buf = StreamBuffer::new();
    buf.push_chunk(StreamKind::Text, "remaining content");
    let ops = buf.flush();
    assert_eq!(ops, vec![StreamOp::Text("remaining content".to_string())]);
    assert!(buf.is_empty());
}

#[test]
fn empty_push_reveals_nothing() {
    let mut buf = StreamBuffer::new();
    assert!(buf.push_text("").is_empty());
    assert!(buf.push_reasoning("").is_empty());
    assert!(buf.is_empty());
}

#[test]
fn paced_reveal_spreads_a_burst_over_multiple_frames() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, &"a".repeat(40));

    let sizes = drain_frames(&mut buf, start, Duration::from_millis(16));
    let total: usize = sizes.iter().sum();
    assert_eq!(total, 40);
    assert!(
        sizes.len() >= 3,
        "a 40-char burst should reveal across multiple frames, got {sizes:?}"
    );
    // No single 16ms frame should dump the whole burst.
    assert!(
        sizes.iter().all(|&n| n < 40),
        "no frame should reveal the entire burst, got {sizes:?}"
    );
}

#[test]
fn large_single_burst_is_bounded_by_wall_clock_reveal_rate() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, &"a".repeat(3_356));

    let sizes = drain_frames(&mut buf, start, Duration::from_millis(50));
    assert_eq!(sizes.iter().sum::<usize>(), 3_356);
    assert!(
        sizes.iter().all(|&n| n <= 48),
        "a 50ms paced frame must reveal at most 48 chars: {sizes:?}"
    );
    assert!(
        sizes.len() >= 70,
        "the burst should drain smoothly over several seconds: {} frames",
        sizes.len()
    );
}

#[test]
fn reveal_ceiling_is_independent_of_redraw_cadence() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, &"b".repeat(1_000));

    let sizes = drain_frames(&mut buf, start, Duration::from_millis(16));
    assert_eq!(sizes.iter().sum::<usize>(), 1_000);
    assert!(
        sizes.iter().all(|&n| n <= 16),
        "a 16ms paced frame must reveal at most 16 chars: {sizes:?}"
    );
}

#[test]
fn frequent_push_calls_cannot_bypass_the_wall_clock_ceiling() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, &"c".repeat(1_000));

    let first_at = start + Duration::from_millis(50);
    let mut revealed = op_chars(&buf.reveal_now(first_at));
    for _ in 0..100 {
        // Simulate many provider callbacks before the clock advances to the
        // next redraw frame. They must not each receive a free character.
        revealed += op_chars(&buf.reveal_now(first_at));
    }
    assert_eq!(revealed, 48);

    let second = op_chars(&buf.reveal_now(first_at + Duration::from_millis(50)));
    assert_eq!(second, 48);
}

#[test]
fn reasoning_burst_is_paced_like_text() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Reasoning, &"r".repeat(40));

    let sizes = drain_frames(&mut buf, start, Duration::from_millis(16));
    assert_eq!(sizes.iter().sum::<usize>(), 40);
    assert!(
        sizes.len() >= 3 && sizes.iter().all(|&n| n < 40),
        "reasoning bursts must be paced, got {sizes:?}"
    );
}

#[test]
fn idle_gap_does_not_dump_the_next_burst() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    // Simulate a long connect/tool pause, then a burst arrives.
    let arrival = start + Duration::from_secs(5);
    buf.push_chunk(StreamKind::Text, &"b".repeat(30));
    let first = op_chars(&buf.reveal_now(arrival));
    assert!(
        first < 30,
        "the idle gap must not bank budget that dumps the burst, revealed {first}"
    );
    // The remainder still drains over subsequent frames.
    let sizes = drain_frames(&mut buf, arrival, Duration::from_millis(16));
    assert_eq!(first + sizes.iter().sum::<usize>(), 30);
}

#[test]
fn bursty_and_steady_feeds_reveal_at_similar_smoothness() {
    // Steady (OpenAI-like): 4 chars every frame.
    let start = Instant::now();
    let frame = Duration::from_millis(16);
    let mut steady = StreamBuffer::new();
    steady.last_reveal = start;
    let mut steady_sizes = Vec::new();
    let mut t = start;
    for _ in 0..40 {
        t += frame;
        steady.push_chunk(StreamKind::Text, "abcd");
        let chars = op_chars(&steady.reveal_now(t));
        if chars > 0 {
            steady_sizes.push(chars);
        }
    }
    steady_sizes.extend(drain_frames(&mut steady, t, frame));

    // Bursty (Anthropic-like): 24 chars every 6th frame.
    let mut bursty = StreamBuffer::new();
    bursty.last_reveal = start;
    let mut bursty_sizes = Vec::new();
    let mut t = start;
    for i in 0..60 {
        t += frame;
        if i % 6 == 0 {
            bursty.push_chunk(StreamKind::Text, &"x".repeat(24));
        }
        let chars = op_chars(&bursty.reveal_now(t));
        if chars > 0 {
            bursty_sizes.push(chars);
        }
    }
    bursty_sizes.extend(drain_frames(&mut bursty, t, frame));

    let max_burst = *bursty_sizes.iter().max().unwrap();
    // The whole 24-char clump must never appear in a single frame; pacing
    // should break it into smaller per-frame reveals like the steady feed.
    assert!(
        max_burst < 24,
        "bursty feed should be smoothed, max frame reveal was {max_burst} ({bursty_sizes:?})"
    );
}

#[test]
fn bursty_reasoning_feed_is_smoothed() {
    let start = Instant::now();
    let frame = Duration::from_millis(16);
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    let mut sizes = Vec::new();
    let mut t = start;
    for i in 0..60 {
        t += frame;
        if i % 6 == 0 {
            buf.push_chunk(StreamKind::Reasoning, &"y".repeat(24));
        }
        let chars = op_chars(&buf.reveal_now(t));
        if chars > 0 {
            sizes.push(chars);
        }
    }
    sizes.extend(drain_frames(&mut buf, t, frame));
    let max_burst = *sizes.iter().max().unwrap();
    assert!(
        max_burst < 24,
        "bursty reasoning should be smoothed, max frame reveal was {max_burst} ({sizes:?})"
    );
}

#[test]
fn ordering_is_preserved_across_kinds_and_markers() {
    let mut buf = StreamBuffer::new();
    let mut ops = Vec::new();
    ops.extend(buf.push_reasoning("think think"));
    ops.extend(buf.push_close_reasoning());
    ops.extend(buf.push_text("answer one"));
    ops.extend(buf.push_reasoning("more thinking"));
    ops.extend(buf.push_text("answer two"));
    ops.extend(buf.flush());

    let trace = flatten(ops);
    assert_eq!(
        trace,
        vec![
            ('r', "think think".to_string()),
            ('c', String::new()),
            ('t', "answer one".to_string()),
            ('r', "more thinking".to_string()),
            // push_text auto-queued the close marker for the reopened region.
            ('c', String::new()),
            ('t', "answer two".to_string()),
        ]
    );
    assert!(buf.is_empty());
}

#[test]
fn close_marker_waits_for_buffered_reasoning() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Reasoning, &"z".repeat(60));
    buf.reasoning_open = true;
    // Marker queued behind a large backlog: nothing closes yet.
    let immediate = buf.push_close_reasoning();
    assert!(
        !immediate.contains(&StreamOp::CloseReasoning),
        "close must not jump ahead of buffered reasoning"
    );
    // Drain everything; the close marker must come after all reasoning chars.
    let mut all = immediate;
    let mut t = start;
    let mut guard = 0;
    while !buf.is_empty() {
        t += Duration::from_millis(16);
        all.extend(buf.reveal_now(t));
        guard += 1;
        assert!(guard < 100_000);
    }
    let close_idx = all
        .iter()
        .position(|op| matches!(op, StreamOp::CloseReasoning))
        .expect("close marker must drain");
    assert_eq!(close_idx, all.len() - 1);
    let reasoning_chars: usize = all
        .iter()
        .map(|op| match op {
            StreamOp::Reasoning(t) => t.chars().count(),
            _ => 0,
        })
        .sum();
    assert_eq!(reasoning_chars, 60);
}

#[test]
fn whitespace_text_does_not_close_reasoning() {
    let mut buf = StreamBuffer::new();
    let mut ops = Vec::new();
    ops.extend(buf.push_reasoning("thinking"));
    ops.extend(buf.push_text("\n"));
    ops.extend(buf.push_reasoning(" still thinking"));
    ops.extend(buf.flush());
    assert!(
        !ops.iter().any(|op| matches!(op, StreamOp::CloseReasoning)),
        "whitespace-only text must not close the reasoning region: {ops:?}"
    );
}

#[test]
fn marker_only_queue_emits_immediately() {
    let mut buf = StreamBuffer::new();
    buf.reasoning_open = true;
    let ops = buf.push_close_reasoning();
    assert_eq!(ops, vec![StreamOp::CloseReasoning]);
    assert!(buf.is_empty());
}

#[test]
fn reveal_respects_utf8_boundaries() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, &"é".repeat(40));

    let sizes = drain_frames(&mut buf, start, Duration::from_millis(16));
    assert_eq!(sizes.iter().sum::<usize>(), 40);
}

#[test]
fn small_trailing_text_eventually_drains() {
    let start = Instant::now();
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    buf.push_chunk(StreamKind::Text, "hi");
    let sizes = drain_frames(&mut buf, start, Duration::from_millis(16));
    assert_eq!(sizes.iter().sum::<usize>(), 2);
}

#[test]
fn jitter_profile_shows_reveals_smoother_than_arrivals() {
    let start = Instant::now();
    let frame = Duration::from_millis(16);
    let mut buf = StreamBuffer::new();
    buf.last_reveal = start;
    let mut t = start;
    for i in 0..120 {
        t += frame;
        if i % 6 == 0 {
            buf.push_chunk(StreamKind::Reasoning, &"j".repeat(24));
        }
        buf.reveal_now(t);
    }
    drain_frames(&mut buf, t, frame);
    let profile = buf.jitter_profile();
    assert!(profile.reasoning_arrivals.events > 0);
    assert!(profile.reasoning_reveals.events > 0);
    assert_eq!(
        profile.reasoning_arrivals.total_chars,
        profile.reasoning_reveals.total_chars
    );
    // Reveals must be meaningfully smoother (per-event max far below the
    // arrival burst size).
    assert!(
        profile.reasoning_reveals.max_chunk < profile.reasoning_arrivals.max_chunk,
        "reveal max chunk {} should be below arrival burst {}",
        profile.reasoning_reveals.max_chunk,
        profile.reasoning_arrivals.max_chunk
    );
}
