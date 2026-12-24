// Purpose: Summarize frame times, Mermaid work and the display policy.
// Invariants: An empty sample set gives zero values.
// Outbound module/file tree:
// src/bin/tui_bench/summaries.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
use jcode::perf::TuiPerfPolicy;
use serde::Serialize;

fn percentile_ms(samples_ms: &[f64], percentile: f64) -> f64 {
    if samples_ms.is_empty() {
        return 0.0;
    }
    let percentile = percentile.clamp(0.0, 1.0);
    let rank = ((samples_ms.len() - 1) as f64 * percentile).round() as usize;
    samples_ms[rank.min(samples_ms.len() - 1)]
}

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct TimingSummary {
    pub(super) avg_ms: f64,
    pub(super) p50_ms: f64,
    pub(super) p95_ms: f64,
    pub(super) p99_ms: f64,
    pub(super) max_ms: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct SidePanelFrameProfile {
    pub(super) frame: usize,
    pub(super) ms: f64,
    pub(super) markdown_renders: u64,
    pub(super) mermaid_requests: u64,
    pub(super) mermaid_cache_hits: u64,
    pub(super) mermaid_cache_misses: u64,
    pub(super) mermaid_render_success: u64,
    pub(super) side_panel_markdown_hits: u64,
    pub(super) side_panel_markdown_misses: u64,
    pub(super) side_panel_render_hits: u64,
    pub(super) side_panel_render_misses: u64,
    pub(super) deferred_pending_after: usize,
    pub(super) deferred_enqueued: u64,
    pub(super) deferred_deduped: u64,
    pub(super) deferred_worker_renders: u64,
    pub(super) image_state_hits: u64,
    pub(super) image_state_misses: u64,
    pub(super) fit_state_reuse_hits: u64,
    pub(super) fit_protocol_rebuilds: u64,
    pub(super) viewport_state_reuse_hits: u64,
    pub(super) viewport_protocol_rebuilds: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct MermaidUiBenchmarkSummary {
    pub(super) protocol_supported: bool,
    pub(super) protocol: Option<String>,
    pub(super) pending_frames: usize,
    pub(super) protocol_render_frames: usize,
    pub(super) protocol_rebuild_frames: usize,
    pub(super) first_worker_render_frame: Option<usize>,
    pub(super) first_protocol_render_frame: Option<usize>,
    pub(super) first_deferred_idle_frame: Option<usize>,
    pub(super) time_to_first_worker_render_ms: Option<f64>,
    pub(super) time_to_first_protocol_render_ms: Option<f64>,
    pub(super) time_to_deferred_idle_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct TuiPolicySummary {
    pub(super) source: String,
    pub(super) tier: String,
    pub(super) redraw_fps: u32,
    pub(super) animation_fps: u32,
    pub(super) enable_decorative_animations: bool,
    pub(super) enable_focus_change: bool,
    pub(super) enable_mouse_capture: bool,
    pub(super) enable_keyboard_enhancement: bool,
    pub(super) simplified_model_picker: bool,
    pub(super) linked_side_panel_refresh_ms: u64,
}

pub(super) fn summarize_policy(source: &str, policy: TuiPerfPolicy) -> TuiPolicySummary {
    TuiPolicySummary {
        source: source.to_string(),
        tier: policy.tier.label().to_string(),
        redraw_fps: policy.redraw_fps,
        animation_fps: policy.animation_fps,
        enable_decorative_animations: policy.enable_decorative_animations,
        enable_focus_change: policy.enable_focus_change,
        enable_mouse_capture: policy.enable_mouse_capture,
        enable_keyboard_enhancement: policy.enable_keyboard_enhancement,
        simplified_model_picker: policy.simplified_model_picker,
        linked_side_panel_refresh_ms: policy.linked_side_panel_refresh_interval.as_millis() as u64,
    }
}

pub(super) fn summarize_timing(samples_ms: &[f64]) -> TimingSummary {
    if samples_ms.is_empty() {
        return TimingSummary::default();
    }
    let mut sorted = samples_ms.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    TimingSummary {
        avg_ms: samples_ms.iter().sum::<f64>() / samples_ms.len() as f64,
        p50_ms: percentile_ms(&sorted, 0.50),
        p95_ms: percentile_ms(&sorted, 0.95),
        p99_ms: percentile_ms(&sorted, 0.99),
        max_ms: sorted.last().copied().unwrap_or(0.0),
    }
}

pub(super) fn summarize_mermaid_ui(
    profiles: &[SidePanelFrameProfile],
    protocol_supported: bool,
    protocol: Option<String>,
) -> MermaidUiBenchmarkSummary {
    let mut elapsed_ms = 0.0;
    let mut first_worker_render_frame = None;
    let mut first_protocol_render_frame = None;
    let mut first_deferred_idle_frame = None;
    let mut saw_pending = false;
    let mut pending_frames = 0usize;
    let mut protocol_render_frames = 0usize;
    let mut protocol_rebuild_frames = 0usize;
    let mut time_to_first_worker_render_ms = None;
    let mut time_to_first_protocol_render_ms = None;
    let mut time_to_deferred_idle_ms = None;

    for profile in profiles {
        elapsed_ms += profile.ms;
        if profile.deferred_pending_after > 0 {
            saw_pending = true;
            pending_frames += 1;
        }
        if first_worker_render_frame.is_none() && profile.deferred_worker_renders > 0 {
            first_worker_render_frame = Some(profile.frame);
            time_to_first_worker_render_ms = Some(elapsed_ms);
        }
        let protocol_rendered = profile.image_state_hits > 0
            || profile.image_state_misses > 0
            || profile.fit_state_reuse_hits > 0
            || profile.fit_protocol_rebuilds > 0
            || profile.viewport_state_reuse_hits > 0
            || profile.viewport_protocol_rebuilds > 0;
        if protocol_rendered {
            protocol_render_frames += 1;
            if first_protocol_render_frame.is_none() {
                first_protocol_render_frame = Some(profile.frame);
                time_to_first_protocol_render_ms = Some(elapsed_ms);
            }
        }
        if profile.fit_protocol_rebuilds > 0 || profile.viewport_protocol_rebuilds > 0 {
            protocol_rebuild_frames += 1;
        }
        if saw_pending && first_deferred_idle_frame.is_none() && profile.deferred_pending_after == 0
        {
            first_deferred_idle_frame = Some(profile.frame);
            time_to_deferred_idle_ms = Some(elapsed_ms);
        }
    }

    MermaidUiBenchmarkSummary {
        protocol_supported,
        protocol,
        pending_frames,
        protocol_render_frames,
        protocol_rebuild_frames,
        first_worker_render_frame,
        first_protocol_render_frame,
        first_deferred_idle_frame,
        time_to_first_worker_render_ms,
        time_to_first_protocol_render_ms,
        time_to_deferred_idle_ms,
    }
}
