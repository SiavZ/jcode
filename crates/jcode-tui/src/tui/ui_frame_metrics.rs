// Purpose: Finish the timing of each frame and keep a bounded history of slow frames.
// Invariants: A secondary render is not measured. The history is bounded and slow-frame logging is rate limited.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui/profile.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/draw_calls.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/resources.rs
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

use serde::Serialize;
use std::collections::{VecDeque, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[path = "ui_frame_metrics/draw_calls.rs"]
mod draw_calls;
#[path = "ui_frame_metrics/flicker.rs"]
mod flicker;
#[path = "ui_frame_metrics/perf_stats.rs"]
mod perf_stats;
#[path = "ui_frame_metrics/resources.rs"]
mod resources;
#[cfg(test)]
use draw_calls::{DRAW_CALL_HISTORY_MAX_SAMPLES, draw_call_history};
pub(crate) use draw_calls::{
    DrawCallAttribution, FrameInputAttribution, changed_cells_wanted, debug_draw_call_history,
    frame_input_attribution_snapshot, key_to_paint_debug_json, note_frame_painted,
    note_key_event_read, record_draw_call_attribution, set_frame_input_attribution,
};
pub(super) use flicker::FLICKER_NOTICE_COPY_KEY;
#[cfg(test)]
pub(crate) use flicker::clear_flicker_frame_history_for_tests;
pub(crate) use flicker::{
    FlickerFrameSample, debug_flicker_frame_history, recent_flicker_copy_target_for_key,
    recent_flicker_ui_notice, record_flicker_frame_sample,
};
pub(crate) use perf_stats::FramePerfStats;
use perf_stats::duration_ms;
pub(super) use perf_stats::{
    ChatLayoutMetrics, FullPrepPhaseMetrics, ViewportMetrics, frame_perf_stats_snapshot,
    note_body_built, note_body_cache_hit, note_body_cache_lookup, note_body_cache_miss,
    note_body_incremental_reuse, note_body_request, note_chat_layout, note_full_prep_built,
    note_full_prep_cache_hit, note_full_prep_cache_lookup, note_full_prep_cache_miss,
    note_full_prep_phase_metrics, note_full_prep_request, note_prep_aspect, note_prep_overflow,
    note_prep_prepare_at, note_prep_restage, note_viewport_metrics, reset_frame_perf_stats,
    viewport_stability_hash,
};
#[cfg(test)]
pub(crate) use perf_stats::{body_last_path_for_tests, prepare_at_calls_for_tests};
pub(crate) use resources::FrameResourceAttribution;
pub(super) use resources::begin_frame_resource_sample;
use resources::frame_resource_attribution;

const SLOW_DRAW_ATTRIBUTION_THRESHOLD_MS: f64 = 40.0;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SlowFrameSample {
    pub timestamp_ms: u64,
    pub threshold_ms: f64,
    pub session_id: Option<String>,
    pub session_name: Option<String>,
    pub status: String,
    pub diff_mode: String,
    pub centered: bool,
    pub is_processing: bool,
    pub auto_scroll_paused: bool,
    pub display_messages: usize,
    pub display_messages_version: u64,
    pub user_messages: usize,
    pub queued_messages: usize,
    pub streaming_text_len: usize,
    pub prepare_ms: f64,
    pub draw_ms: f64,
    pub total_ms: f64,
    pub messages_ms: Option<f64>,
    pub input_event: Option<String>,
    pub scroll_delta: Option<i32>,
    pub model_picker_open: bool,
    pub resources: FrameResourceAttribution,
    pub perf: FramePerfStats,
}

#[derive(Default)]
pub(super) struct SlowFrameHistory {
    samples: VecDeque<SlowFrameSample>,
    last_log_at_ms: Option<u64>,
}

const SLOW_FRAME_HISTORY_MAX_SAMPLES: usize = 128;
const SLOW_FRAME_LOG_INTERVAL_MS: u64 = 1_000;

static SLOW_FRAME_HISTORY: OnceLock<Mutex<SlowFrameHistory>> = OnceLock::new();

fn slow_frame_history() -> &'static Mutex<SlowFrameHistory> {
    SLOW_FRAME_HISTORY.get_or_init(|| Mutex::new(SlowFrameHistory::default()))
}

pub(crate) fn wall_clock_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn slow_frame_threshold_ms() -> f64 {
    static THRESHOLD_MS: OnceLock<f64> = OnceLock::new();
    *THRESHOLD_MS.get_or_init(|| {
        jcode_env::var("JCODE_TUI_SLOW_FRAME_MS")
            .ok()
            .and_then(|raw| raw.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(40.0)
    })
}

pub(super) fn finalize_frame_metrics(
    app: &dyn TuiState,
    total_start: Instant,
    prep_elapsed: Duration,
    draw_elapsed: Duration,
    messages_ms: Option<f64>,
) {
    if super::secondary_render_active() {
        return;
    }
    if profile_enabled() {
        record_profile(prep_elapsed, draw_elapsed, total_start.elapsed());
    }

    let total_elapsed = total_start.elapsed();
    let total_ms = total_elapsed.as_secs_f64() * 1000.0;
    let perf = frame_perf_stats_snapshot();
    record_flicker_frame_sample(FlickerFrameSample {
        timestamp_ms: wall_clock_ms(),
        session_id: app.current_session_id(),
        session_name: app.session_display_name(),
        display_messages_version: app.display_messages_version(),
        diff_mode: format!("{:?}", app.diff_mode()),
        centered: app.centered_mode(),
        is_processing: app.is_processing(),
        auto_scroll_paused: app.auto_scroll_paused(),
        scroll: perf.viewport_scroll,
        visible_end: perf.viewport_visible_end,
        visible_lines: perf.viewport_visible_lines,
        total_wrapped_lines: perf.viewport_total_wrapped_lines,
        prompt_preview_lines: perf.viewport_prompt_preview_lines,
        messages_area_width: perf.messages_area_width,
        messages_area_height: perf.messages_area_height,
        content_width: perf.viewport_content_width,
        chat_scrollbar_visible: perf.chat_scrollbar_visible,
        visible_hash: perf.viewport_stability_hash,
        visible_streaming_hash: perf.viewport_visible_streaming_hash,
        visible_batch_progress_hash: perf.viewport_visible_batch_progress_hash,
        total_ms,
        prepare_ms: prep_elapsed.as_secs_f64() * 1000.0,
        draw_ms: draw_elapsed.as_secs_f64() * 1000.0,
    });

    let threshold_ms = slow_frame_threshold_ms();
    if total_ms >= threshold_ms {
        let input = frame_input_attribution_snapshot();
        record_slow_frame_sample(SlowFrameSample {
            timestamp_ms: wall_clock_ms(),
            threshold_ms,
            session_id: app.current_session_id(),
            session_name: app.session_display_name(),
            status: format!("{:?}", app.status()),
            diff_mode: format!("{:?}", app.diff_mode()),
            centered: app.centered_mode(),
            is_processing: app.is_processing(),
            auto_scroll_paused: app.auto_scroll_paused(),
            display_messages: app.display_messages().len(),
            display_messages_version: app.display_messages_version(),
            user_messages: app.display_user_message_count(),
            queued_messages: app.queued_messages().len(),
            streaming_text_len: app.streaming_text().len(),
            prepare_ms: prep_elapsed.as_secs_f64() * 1000.0,
            draw_ms: draw_elapsed.as_secs_f64() * 1000.0,
            total_ms,
            messages_ms,
            input_event: input.event,
            scroll_delta: input.scroll_delta,
            model_picker_open: input.model_picker_open,
            resources: frame_resource_attribution(total_elapsed),
            perf,
        });
    }
}

pub(crate) fn record_slow_frame_sample(sample: SlowFrameSample) {
    let mut history = slow_frame_history()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    history.samples.push_back(sample.clone());
    while history.samples.len() > SLOW_FRAME_HISTORY_MAX_SAMPLES {
        history.samples.pop_front();
    }

    let severe = sample.total_ms >= sample.threshold_ms * 2.0;
    let should_log = severe
        || history
            .last_log_at_ms
            .map(|last| sample.timestamp_ms.saturating_sub(last) >= SLOW_FRAME_LOG_INTERVAL_MS)
            .unwrap_or(true);
    if should_log {
        history.last_log_at_ms = Some(sample.timestamp_ms);
        if let Ok(payload) = serde_json::to_string(&sample) {
            crate::logging::warn(&format!("TUI_SLOW_FRAME {}", payload));
        } else {
            crate::logging::warn(&format!(
                "TUI_SLOW_FRAME total_ms={:.2} prepare_ms={:.2} draw_ms={:.2}",
                sample.total_ms, sample.prepare_ms, sample.draw_ms
            ));
        }
    }
}

pub(crate) fn debug_slow_frame_history(limit: usize) -> serde_json::Value {
    let history = slow_frame_history()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let take = limit.clamp(1, SLOW_FRAME_HISTORY_MAX_SAMPLES);
    let samples: Vec<SlowFrameSample> = history
        .samples
        .iter()
        .rev()
        .take(take)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    let max_total_ms = samples
        .iter()
        .map(|sample| sample.total_ms)
        .fold(0.0, f64::max);
    let max_prepare_ms = samples
        .iter()
        .map(|sample| sample.prepare_ms)
        .fold(0.0, f64::max);
    let max_draw_ms = samples
        .iter()
        .map(|sample| sample.draw_ms)
        .fold(0.0, f64::max);

    serde_json::json!({
        "threshold_ms": slow_frame_threshold_ms(),
        "buffered_samples": history.samples.len(),
        "returned_samples": samples.len(),
        "summary": {
            "max_total_ms": max_total_ms,
            "max_prepare_ms": max_prepare_ms,
            "max_draw_ms": max_draw_ms,
        },
        "samples": samples,
    })
}

#[cfg(test)]
pub(crate) fn clear_slow_frame_history_for_tests() {
    let mut history = slow_frame_history()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    history.samples.clear();
    history.last_log_at_ms = None;
    reset_frame_perf_stats();
    set_last_chat_scrollbar_visible(false);
}

#[cfg(test)]
mod draw_call_tests {
    use super::*;

    fn sample(timestamp_ms: u64, render_ms: f64, changed: Option<usize>) -> DrawCallAttribution {
        DrawCallAttribution {
            timestamp_ms,
            total_ms: render_ms + 1.0,
            render_ms,
            backend_flush_ms: 1.0,
            changed_cells: changed,
            total_cells: Some(1000),
            force_full_redraw: false,
            input: FrameInputAttribution::default(),
        }
    }

    fn clear_draw_call_history() {
        draw_call_history()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    #[test]
    fn draw_call_history_records_all_draws_and_summarizes() {
        // Single test covers both summary math and the ring-buffer bound so we
        // never race two tests on the shared static history.
        clear_draw_call_history();
        record_draw_call_attribution(sample(1_000, 2.0, Some(50)));
        record_draw_call_attribution(sample(1_033, 4.0, Some(150)));
        record_draw_call_attribution(sample(1_066, 6.0, Some(250)));

        let payload = debug_draw_call_history(8);
        assert_eq!(payload["buffered_samples"], 3);
        assert_eq!(payload["window_ms"], 66);
        // (3 - 1) draws / 66ms window ~= 30.3 draws/sec
        let dps = payload["summary"]["draws_per_second"].as_f64().unwrap();
        assert!((dps - 30.30).abs() < 0.5, "draws_per_second = {dps}");
        let avg_render = payload["summary"]["render_ms"]["avg"].as_f64().unwrap();
        assert!((avg_render - 4.0).abs() < 1e-9);
        // (50 + 150 + 250) / 3 / 1000 = 0.15
        let ratio = payload["summary"]["avg_changed_cell_ratio"]
            .as_f64()
            .unwrap();
        assert!((ratio - 0.15).abs() < 1e-9, "ratio = {ratio}");
        assert_eq!(payload["samples"].as_array().unwrap().len(), 3);

        // The ring buffer stays bounded.
        clear_draw_call_history();
        for i in 0..(DRAW_CALL_HISTORY_MAX_SAMPLES + 10) {
            record_draw_call_attribution(sample(i as u64, 1.0, None));
        }
        let payload = debug_draw_call_history(DRAW_CALL_HISTORY_MAX_SAMPLES);
        assert_eq!(payload["buffered_samples"], DRAW_CALL_HISTORY_MAX_SAMPLES);
        clear_draw_call_history();
    }

    #[test]
    fn stability_hash_span_iteration_matches_plain_text_hash() {
        use ratatui::text::{Line, Span};
        // The span-iteration hash must equal what hashing the concatenated
        // plain text produced before the optimization, so historical hash
        // comparisons (flicker detection) stay stable across span splits.
        let split = vec![
            Line::from(vec![Span::raw("hello "), Span::raw("world")]),
            Line::from("second line"),
        ];
        let merged = vec![Line::from("hello world"), Line::from("second line")];
        let a = viewport_stability_hash(&split, &[1], 80, 2);
        let b = viewport_stability_hash(&merged, &[1], 80, 2);
        assert_eq!(a, b);

        // Differing content must still differ.
        let other = vec![Line::from("hello world!"), Line::from("second line")];
        let c = viewport_stability_hash(&other, &[1], 80, 2);
        assert_ne!(a, c);
    }
}
