// Purpose: Record terminal draw calls, their input cause and the time from key press to paint.
// Invariants: The history is bounded. Changed cells are counted only when a debug reader asked for them.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_frame_metrics/draw_calls.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct FrameInputAttribution {
    pub event: Option<String>,
    pub scroll_delta: Option<i32>,
    pub model_picker_open: bool,
}

/// Milliseconds from reading a key event off the terminal to the frame carrying
/// it being flushed, for the most recent keystrokes.
///
/// This is the number the user actually feels, and nothing measured it: existing
/// stats cover render and flush cost *within* a draw, so a keystroke that waited
/// a long time before any draw started looked perfectly fast. Kept as a small
/// ring so a single unlucky frame cannot be mistaken for a trend.
static KEY_TO_PAINT_MS: Mutex<Vec<f64>> = Mutex::new(Vec::new());

/// When the pending keystroke was read, if a frame carrying it has not yet been
/// flushed. Only the oldest unpainted keystroke is tracked: that is the one whose
/// latency the user perceives, and it bounds the rest.
static PENDING_KEY_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Record that a key event was just read from the terminal.
pub(crate) fn note_key_event_read() {
    let mut slot = PENDING_KEY_AT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.is_none() {
        *slot = Some(std::time::Instant::now());
    }
}

/// Record that a frame has been flushed, closing out any pending keystroke.
pub(crate) fn note_frame_painted() {
    let pending = {
        let mut slot = PENDING_KEY_AT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.take()
    };
    if let Some(at) = pending {
        let mut samples = KEY_TO_PAINT_MS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        samples.push(at.elapsed().as_secs_f64() * 1000.0);
        const MAX_SAMPLES: usize = 64;
        if samples.len() > MAX_SAMPLES {
            let excess = samples.len() - MAX_SAMPLES;
            samples.drain(0..excess);
        }
    }
}

/// Key-to-paint latency summary for `draw-stats`.
pub(crate) fn key_to_paint_debug_json() -> serde_json::Value {
    let samples = KEY_TO_PAINT_MS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    if samples.is_empty() {
        return serde_json::Value::Null;
    }
    let mut sorted = samples.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pick = |q: f64| sorted[((sorted.len() as f64 * q) as usize).min(sorted.len() - 1)];
    serde_json::json!({
        "samples": sorted.len(),
        "p50_ms": pick(0.5),
        "p95_ms": pick(0.95),
        "max_ms": sorted[sorted.len() - 1],
    })
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DrawCallAttribution {
    pub timestamp_ms: u64,
    pub total_ms: f64,
    pub render_ms: f64,
    pub backend_flush_ms: f64,
    pub changed_cells: Option<usize>,
    pub total_cells: Option<usize>,
    pub force_full_redraw: bool,
    pub input: FrameInputAttribution,
}

fn frame_input_attribution_slot() -> &'static Mutex<FrameInputAttribution> {
    static SLOT: OnceLock<Mutex<FrameInputAttribution>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(FrameInputAttribution::default()))
}

pub(crate) fn set_frame_input_attribution(attribution: FrameInputAttribution) {
    let mut guard = frame_input_attribution_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = attribution;
}

pub(crate) fn frame_input_attribution_snapshot() -> FrameInputAttribution {
    frame_input_attribution_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

pub(crate) fn record_draw_call_attribution(sample: DrawCallAttribution) {
    {
        let mut history = draw_call_history()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.push_back(sample.clone());
        while history.len() > DRAW_CALL_HISTORY_MAX_SAMPLES {
            history.pop_front();
        }
    }
    if sample.total_ms < SLOW_DRAW_ATTRIBUTION_THRESHOLD_MS {
        return;
    }
    if let Ok(payload) = serde_json::to_string(&sample) {
        crate::logging::warn(&format!("TUI_DRAW_CALL {}", payload));
    }
}

pub(super) const DRAW_CALL_HISTORY_MAX_SAMPLES: usize = 240;

static DRAW_CALL_HISTORY: OnceLock<Mutex<VecDeque<DrawCallAttribution>>> = OnceLock::new();

pub(super) fn draw_call_history() -> &'static Mutex<VecDeque<DrawCallAttribution>> {
    DRAW_CALL_HISTORY.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Rolling summary + recent samples of every `terminal.draw` call. Unlike the
/// slow-frame history this covers *all* draws, so it attributes steady-state
/// streaming render cost (issue #392): how long the render-into-buffer pass
/// takes, how much of the terminal actually changed per frame, and the
/// effective draw rate.
static CHANGED_CELLS_WANTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether per-frame changed-cell counting is wanted. Counting compares the
/// whole screen every frame (a few % of release CPU), and only the
/// `draw-stats` debug command reads it, so it turns on at first request.
pub(crate) fn changed_cells_wanted() -> bool {
    CHANGED_CELLS_WANTED.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn debug_draw_call_history(limit: usize) -> serde_json::Value {
    CHANGED_CELLS_WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
    let history = draw_call_history()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let samples: Vec<&DrawCallAttribution> = history.iter().collect();
    if samples.is_empty() {
        return serde_json::json!({
            "buffered_samples": 0,
            "idle_animation": crate::tui::ui::idle_animation_debug_json(),
            "summary": serde_json::Value::Null,
            "samples": [],
        });
    }

    let mut render_ms: Vec<f64> = samples.iter().map(|s| s.render_ms).collect();
    let mut total_ms: Vec<f64> = samples.iter().map(|s| s.total_ms).collect();
    render_ms.sort_by(|a, b| a.total_cmp(b));
    total_ms.sort_by(|a, b| a.total_cmp(b));

    let changed_ratios: Vec<f64> = samples
        .iter()
        .filter_map(|s| match (s.changed_cells, s.total_cells) {
            (Some(changed), Some(total)) if total > 0 => Some(changed as f64 / total as f64),
            _ => None,
        })
        .collect();
    let avg_changed_ratio = if changed_ratios.is_empty() {
        None
    } else {
        Some(changed_ratios.iter().sum::<f64>() / changed_ratios.len() as f64)
    };

    let window_ms = samples
        .last()
        .map(|last| last.timestamp_ms)
        .zip(samples.first().map(|first| first.timestamp_ms))
        .map(|(last, first)| last.saturating_sub(first))
        .unwrap_or(0);
    let draws_per_second = if window_ms > 0 && samples.len() > 1 {
        Some((samples.len() as f64 - 1.0) * 1000.0 / window_ms as f64)
    } else {
        None
    };

    let take = limit.clamp(1, DRAW_CALL_HISTORY_MAX_SAMPLES);
    let recent: Vec<&DrawCallAttribution> =
        samples.iter().rev().take(take).rev().copied().collect();

    serde_json::json!({
        "buffered_samples": samples.len(),
        "window_ms": window_ms,
        "idle_animation": crate::tui::ui::idle_animation_debug_json(),
        "summary": {
            "draws_per_second": draws_per_second,
            "render_ms": {
                "avg": render_ms.iter().sum::<f64>() / render_ms.len() as f64,
                "p50": percentile(&render_ms, 0.50),
                "p95": percentile(&render_ms, 0.95),
                "max": percentile(&render_ms, 1.0),
            },
            "total_ms": {
                "avg": total_ms.iter().sum::<f64>() / total_ms.len() as f64,
                "p50": percentile(&total_ms, 0.50),
                "p95": percentile(&total_ms, 0.95),
                "max": percentile(&total_ms, 1.0),
            },
            "avg_changed_cell_ratio": avg_changed_ratio,
        },
        "samples": recent,
    })
}
