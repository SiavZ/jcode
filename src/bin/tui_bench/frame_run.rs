// Purpose: Render each frame of a mode and record what it cost.
// Invariants: Only the draw call is inside the frame timer.
// Outbound module/file tree:
// src/bin/tui_bench/frame_run.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: anyhow [runtime]
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// ├── src/bin/tui_bench/bench_args.rs
// ├── src/bin/tui_bench/bench_state.rs
// └── src/bin/tui_bench/summaries.rs
use super::bench_args::{Args, BenchMode};
use super::bench_state::BenchState;
use super::summaries::SidePanelFrameProfile;
use anyhow::Result;
use jcode::tui::ProcessingStatus;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::time::{Duration, Instant};

/// Raw measurements of one benchmark run.
pub(super) struct FrameRun {
    pub(super) elapsed: Duration,
    pub(super) frame_times_ms: Vec<f64>,
    pub(super) copy_extract_times_ms: Vec<f64>,
    pub(super) copy_extract_bytes: usize,
    pub(super) side_panel_profiles: Vec<SidePanelFrameProfile>,
}

/// Render every frame of the selected mode and record what it cost.
pub(super) fn run_frames(
    args: &Args,
    state: &mut BenchState,
    stream_text: &str,
    profile_side_panel: bool,
) -> Result<FrameRun> {
    let backend = TestBackend::new(args.width, args.height);
    let mut terminal = Terminal::new(backend)?;

    let start = Instant::now();
    let mut frame_times_ms: Vec<f64> = Vec::with_capacity(args.frames);
    let mut copy_extract_times_ms: Vec<f64> = Vec::new();
    let mut copy_extract_bytes: usize = 0;
    let mut side_panel_profiles: Vec<SidePanelFrameProfile> = Vec::new();
    for frame in 0..args.frames {
        if args.scroll_cycle > 0 {
            state.scroll_offset = frame % args.scroll_cycle;
            if matches!(args.mode, BenchMode::FileDiff) {
                state.diff_pane_scroll = (frame * 3) % args.scroll_cycle.max(1);
            } else if matches!(args.mode, BenchMode::SidePanel) {
                state.diff_pane_scroll = (frame * 3) % args.scroll_cycle.max(1);
                state.diff_pane_scroll_x = if frame % 2 == 0 { 0 } else { 2 };
            }
        }
        if matches!(args.mode, BenchMode::SidePanel)
            && args.linked_refresh_every > 0
            && frame > 0
            && frame % args.linked_refresh_every == 0
        {
            state.simulate_linked_refresh()?;
        }
        if matches!(args.mode, BenchMode::Streaming) {
            let chunk_len = ((frame + 1) * args.stream_chunk).min(stream_text.len());
            state.streaming_text = stream_text[..chunk_len].to_string();
            state.is_processing = true;
            state.status = ProcessingStatus::Streaming;
        }
        if matches!(args.mode, BenchMode::CopySelection) {
            let start_line = state.scroll_offset;
            let visible_lines = args.height.saturating_sub(6).max(1) as usize;
            let end_line = start_line.saturating_add(visible_lines.saturating_sub(1));
            state.copy_selection_range = Some(jcode::tui::CopySelectionRange {
                start: jcode::tui::CopySelectionPoint {
                    pane: jcode::tui::CopySelectionPane::Chat,
                    abs_line: start_line,
                    column: 0,
                },
                end: jcode::tui::CopySelectionPoint {
                    pane: jcode::tui::CopySelectionPane::Chat,
                    abs_line: end_line,
                    column: usize::MAX / 4,
                },
            });
        }
        let markdown_before = profile_side_panel.then(jcode::tui::markdown::debug_stats);
        let mermaid_before = profile_side_panel.then(jcode::tui::mermaid::debug_stats);
        let side_panel_before = profile_side_panel.then(jcode::tui::side_panel_debug_stats);
        let frame_start = Instant::now();
        terminal.draw(|f| jcode::tui::render_frame(f, &*state))?;
        let frame_ms = frame_start.elapsed().as_secs_f64() * 1000.0;
        frame_times_ms.push(frame_ms);
        if matches!(args.mode, BenchMode::CopySelection)
            && frame >= args.warmup_frames
            && frame % 8 == 0
            && let Some(range) = state.copy_selection_range
        {
            let copy_start = Instant::now();
            if let Some(text) = jcode::tui::debug_copy_selection_text_for_bench(range) {
                copy_extract_bytes = copy_extract_bytes.saturating_add(text.len());
            }
            copy_extract_times_ms.push(copy_start.elapsed().as_secs_f64() * 1000.0);
        }
        if let (Some(markdown_before), Some(mermaid_before), Some(side_panel_before)) =
            (markdown_before, mermaid_before, side_panel_before)
        {
            let markdown_after = jcode::tui::markdown::debug_stats();
            let mermaid_after = jcode::tui::mermaid::debug_stats();
            let side_panel_after = jcode::tui::side_panel_debug_stats();
            side_panel_profiles.push(SidePanelFrameProfile {
                frame,
                ms: frame_ms,
                markdown_renders: markdown_after
                    .total_renders
                    .saturating_sub(markdown_before.total_renders),
                mermaid_requests: mermaid_after
                    .total_requests
                    .saturating_sub(mermaid_before.total_requests),
                mermaid_cache_hits: mermaid_after
                    .cache_hits
                    .saturating_sub(mermaid_before.cache_hits),
                mermaid_cache_misses: mermaid_after
                    .cache_misses
                    .saturating_sub(mermaid_before.cache_misses),
                mermaid_render_success: mermaid_after
                    .render_success
                    .saturating_sub(mermaid_before.render_success),
                side_panel_markdown_hits: side_panel_after
                    .markdown_cache_hits
                    .saturating_sub(side_panel_before.markdown_cache_hits),
                side_panel_markdown_misses: side_panel_after
                    .markdown_cache_misses
                    .saturating_sub(side_panel_before.markdown_cache_misses),
                side_panel_render_hits: side_panel_after
                    .render_cache_hits
                    .saturating_sub(side_panel_before.render_cache_hits),
                side_panel_render_misses: side_panel_after
                    .render_cache_misses
                    .saturating_sub(side_panel_before.render_cache_misses),
                deferred_pending_after: mermaid_after.deferred_pending,
                deferred_enqueued: mermaid_after
                    .deferred_enqueued
                    .saturating_sub(mermaid_before.deferred_enqueued),
                deferred_deduped: mermaid_after
                    .deferred_deduped
                    .saturating_sub(mermaid_before.deferred_deduped),
                deferred_worker_renders: mermaid_after
                    .deferred_worker_renders
                    .saturating_sub(mermaid_before.deferred_worker_renders),
                image_state_hits: mermaid_after
                    .image_state_hits
                    .saturating_sub(mermaid_before.image_state_hits),
                image_state_misses: mermaid_after
                    .image_state_misses
                    .saturating_sub(mermaid_before.image_state_misses),
                fit_state_reuse_hits: mermaid_after
                    .fit_state_reuse_hits
                    .saturating_sub(mermaid_before.fit_state_reuse_hits),
                fit_protocol_rebuilds: mermaid_after
                    .fit_protocol_rebuilds
                    .saturating_sub(mermaid_before.fit_protocol_rebuilds),
                viewport_state_reuse_hits: mermaid_after
                    .viewport_state_reuse_hits
                    .saturating_sub(mermaid_before.viewport_state_reuse_hits),
                viewport_protocol_rebuilds: mermaid_after
                    .viewport_protocol_rebuilds
                    .saturating_sub(mermaid_before.viewport_protocol_rebuilds),
            });
        }
    }
    let elapsed = start.elapsed();

    Ok(FrameRun {
        elapsed,
        frame_times_ms,
        copy_extract_times_ms,
        copy_extract_bytes,
        side_panel_profiles,
    })
}
