// Purpose: Feed synthetic hash sequences through the recorder to check motion and jarring event counts.
// Invariants: Separate scrolling, resize, pinned rows and small slides from actual jumps, blinks and large insertions.
// Outbound module/file tree:
// crates/jcode-tui-core/src/anchor_stability/tests.rs
// ├── crates/jcode-tui-core/src/anchor_stability.rs
// └── crates/jcode-tui-core/src/anchor_stability/alignment.rs
use super::*;

fn frame(rows: Vec<u64>) -> AnchorFrame {
    AnchorFrame {
        rows,
        width: 80,
        scroll_offset: 0,
        following_tail: true,
        at: Instant::now(),
    }
}

fn hashes(range: std::ops::Range<u64>) -> Vec<u64> {
    range.collect()
}

#[test]
fn first_frame_yields_no_diff() {
    let mut rec = AnchorStabilityRecorder::new();
    assert!(rec.observe(frame(hashes(1..10))).is_none());
}

#[test]
fn identical_frames_report_no_motion() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..10)));
    let diff = rec.observe(frame(hashes(1..10))).unwrap();
    assert_eq!(diff.dominant_shift, 0);
    assert_eq!(diff.displaced_rows, 0);
    assert_eq!(diff.appeared_rows, 0);
    assert_eq!(diff.removed_rows, 0);
    let report = rec.report();
    assert_eq!(report.reposition_events, 0);
    assert_eq!(report.frames_with_changes, 0);
}

#[test]
fn tail_append_scrolls_up_without_jarring_events() {
    // Following the tail: rows shift up by 2, two new rows at the bottom.
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..11))); // rows 1..=10
    let diff = rec.observe(frame(hashes(3..13))).unwrap(); // rows 3..=12
    assert_eq!(diff.dominant_shift, -2);
    assert_eq!(diff.displaced_rows, 0);
    assert_eq!(diff.appeared_rows, 2);
    let report = rec.report();
    assert_eq!(report.reposition_events, 0);
    assert_eq!(report.insertion_above_events, 0);
}

#[test]
fn block_jumping_to_bottom_is_a_reposition() {
    // Rows 1..8 stay anchored; block [100,101] moves from the middle to the
    // bottom (like a reasoning block jumping below new output). Rows 4/5/6
    // shift up by only 2 (within slide tolerance), but the block jumps +3.
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(vec![1, 2, 3, 100, 101, 4, 5, 6]));
    let diff = rec
        .observe(frame(vec![1, 2, 3, 4, 5, 6, 100, 101]))
        .unwrap();
    assert_eq!(diff.dominant_shift, 0, "anchored rows must win the vote");
    assert_eq!(diff.displaced_rows, 2, "100/101 jump beyond tolerance");
    assert_eq!(diff.sliding_rows, 3, "4/5/6 slide up within tolerance");
    let report = rec.report();
    assert_eq!(report.reposition_events, 1);
}

#[test]
fn screen_pinned_footer_rows_are_stationary_not_repositioned() {
    // While the transcript scrolls up (tail-follow), bottom-pinned UI rows
    // (status footer, TPS line) stay at the same screen position. That is
    // intentional viewport-pinned behavior and must not count as a
    // reposition event.
    let mut rec = AnchorStabilityRecorder::new();
    // 8 transcript rows + 2 pinned footer rows (900, 901) at the bottom.
    let mut rows = hashes(1..9);
    rows.extend([900, 901]);
    rec.observe(frame(rows));
    // Transcript scrolls up by 2 (rows 3..=10 now visible); footer stays.
    let mut rows = hashes(3..11);
    rows.extend([900, 901]);
    let diff = rec.observe(frame(rows)).unwrap();
    assert_eq!(diff.dominant_shift, -2);
    assert_eq!(diff.stationary_rows, 2, "footer rows are stationary");
    assert_eq!(diff.displaced_rows, 0, "no true repositions");
    let report = rec.report();
    assert_eq!(report.reposition_events, 0);
    assert_eq!(report.stationary_rows_total, 2);
}

#[test]
fn insertion_above_pushes_content_down() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..11)));
    // Three new rows appear on top; everything else pushed down.
    let mut rows = vec![100, 101, 102];
    rows.extend(hashes(1..8));
    let diff = rec.observe(frame(rows)).unwrap();
    assert_eq!(diff.dominant_shift, 3);
    let report = rec.report();
    assert_eq!(report.insertion_above_events, 1);
}

#[test]
fn large_single_frame_block_is_a_big_pop() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..5)));
    let mut rows = hashes(1..5);
    rows.extend(hashes(100..108)); // 8 new contiguous rows at once
    let diff = rec.observe(frame(rows)).unwrap();
    assert_eq!(diff.largest_appeared_block, 8);
    let report = rec.report();
    assert_eq!(report.big_pop_events, 1);
}

#[test]
fn small_incremental_appends_are_not_big_pops() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..5)));
    let mut rows = hashes(1..5);
    rows.push(100);
    rows.push(101);
    rec.observe(frame(rows)).unwrap();
    let report = rec.report();
    assert_eq!(report.big_pop_events, 0);
}

#[test]
fn blink_detects_row_disappearing_and_returning() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(vec![1, 2, 3, 4]));
    rec.observe(frame(vec![1, 2, 4, 0])); // row 3 vanishes
    let diff = rec.observe(frame(vec![1, 2, 3, 4])).unwrap(); // row 3 returns
    assert_eq!(diff.blinked_rows, 1);
    let report = rec.report();
    assert_eq!(report.blink_events, 1);
}

#[test]
fn scroll_change_skips_classification() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..11)));
    let mut scrolled = frame(hashes(50..60));
    scrolled.scroll_offset = 20;
    let diff = rec.observe(scrolled).unwrap();
    assert!(diff.skipped);
    let report = rec.report();
    assert_eq!(report.frames_skipped_scroll, 1);
    assert_eq!(report.reposition_events, 0);
    assert_eq!(report.mass_reflow_events, 0);
}

#[test]
fn resize_skips_classification() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..11)));
    let mut resized = frame(hashes(100..110));
    resized.width = 120;
    let diff = rec.observe(resized).unwrap();
    assert!(diff.skipped);
    let report = rec.report();
    assert_eq!(report.frames_skipped_resize, 1);
    assert_eq!(report.mass_reflow_events, 0);
}

#[test]
fn mass_reflow_detected_when_most_rows_change() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..21))); // 20 rows
    let diff = rec.observe(frame(hashes(100..120))).unwrap(); // all different
    assert_eq!(diff.matched_rows, 0);
    let report = rec.report();
    assert_eq!(report.mass_reflow_events, 1);
}

#[test]
fn duplicate_hashes_do_not_vote_or_count_as_displaced() {
    // Blank-like duplicate rows (same hash) must not produce false
    // reposition events.
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(vec![7, 7, 1, 2, 7, 7]));
    let diff = rec.observe(frame(vec![7, 7, 1, 2, 7, 7])).unwrap();
    assert_eq!(diff.displaced_rows, 0);
    assert_eq!(diff.dominant_shift, 0);
}

#[test]
fn blank_rows_are_ignored_entirely() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(vec![BLANK_ROW_HASH, 1, BLANK_ROW_HASH, 2]));
    let diff = rec
        .observe(frame(vec![1, BLANK_ROW_HASH, 2, BLANK_ROW_HASH]))
        .unwrap();
    // Both rows shifted up by one (blank movement does not matter).
    assert_eq!(diff.dominant_shift, -1);
    assert_eq!(diff.displaced_rows, 0);
}

#[test]
fn report_counts_appeared_stats() {
    let mut rec = AnchorStabilityRecorder::new();
    rec.observe(frame(hashes(1..5)));
    let mut rows = hashes(1..5);
    rows.extend([100, 101, 102]);
    rec.observe(frame(rows.clone()));
    rows.extend([103]);
    rec.observe(frame(rows));
    let report = rec.report();
    assert_eq!(report.appeared_rows_max, 3);
    assert!(report.appeared_rows_mean > 0.0);
}
