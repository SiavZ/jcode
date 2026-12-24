// Purpose: Define script, trace and benchmark data and summarize diagram timings.
// Invariants: Append trace events only while tracing is enabled and bound percentile selection to the sample range.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/app/debug/presentation.rs
// ├── crates/jcode-tui/src/tui/app/debug/scroll_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/widgets.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/app/debug_script/assertions.rs
// ├── crates/jcode-tui/src/tui/app/shared_names.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
use super::*;
use serde::{Deserialize, Serialize};

fn percentile_ms(samples_ms: &[f64], percentile: f64) -> f64 {
    if samples_ms.is_empty() {
        return 0.0;
    }
    let percentile = percentile.clamp(0.0, 1.0);
    let rank = ((samples_ms.len() - 1) as f64 * percentile).round() as usize;
    samples_ms[rank.min(samples_ms.len() - 1)]
}

fn summarize_mermaid_ui_bench(
    samples: &[MermaidUiBenchSample],
    protocol_supported: bool,
    protocol: Option<String>,
) -> MermaidUiBenchSummary {
    let mut elapsed_ms = 0.0;
    let mut first_worker_render_frame = None;
    let mut first_protocol_render_frame = None;
    let mut first_deferred_idle_frame = None;
    let mut pending_frames = 0usize;
    let mut protocol_render_frames = 0usize;
    let mut protocol_rebuild_frames = 0usize;
    let mut saw_pending = false;
    let mut time_to_first_worker_render_ms = None;
    let mut time_to_first_protocol_render_ms = None;
    let mut time_to_deferred_idle_ms = None;

    for sample in samples {
        elapsed_ms += sample.frame_ms;
        if sample.deferred_pending_after > 0 {
            saw_pending = true;
            pending_frames += 1;
        }
        if first_worker_render_frame.is_none() && sample.deferred_worker_renders > 0 {
            first_worker_render_frame = Some(sample.frame);
            time_to_first_worker_render_ms = Some(elapsed_ms);
        }
        let protocol_rendered = sample.image_state_hits > 0
            || sample.image_state_misses > 0
            || sample.fit_state_reuse_hits > 0
            || sample.fit_protocol_rebuilds > 0
            || sample.viewport_state_reuse_hits > 0
            || sample.viewport_protocol_rebuilds > 0;
        if protocol_rendered {
            protocol_render_frames += 1;
            if first_protocol_render_frame.is_none() {
                first_protocol_render_frame = Some(sample.frame);
                time_to_first_protocol_render_ms = Some(elapsed_ms);
            }
        }
        if sample.fit_protocol_rebuilds > 0 || sample.viewport_protocol_rebuilds > 0 {
            protocol_rebuild_frames += 1;
        }
        if saw_pending && first_deferred_idle_frame.is_none() && sample.deferred_pending_after == 0
        {
            first_deferred_idle_frame = Some(sample.frame);
            time_to_deferred_idle_ms = Some(elapsed_ms);
        }
    }

    MermaidUiBenchSummary {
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

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugSnapshot {
    state: serde_json::Value,
    frame: Option<crate::tui::visual_debug::FrameCapture>,
    recent_messages: Vec<DebugMessage>,
    queued_messages: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugMessage {
    role: String,
    content: String,
    tool_calls: Vec<String>,
    duration_secs: Option<f32>,
    title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DebugAssertion {
    field: String,
    op: String,
    value: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugAssertResult {
    ok: bool,
    field: String,
    op: String,
    expected: serde_json::Value,
    actual: serde_json::Value,
    message: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugStepResult {
    step: String,
    ok: bool,
    detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DebugScript {
    steps: Vec<String>,
    assertions: Vec<DebugAssertion>,
    wait_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugRunReport {
    ok: bool,
    steps: Vec<DebugStepResult>,
    assertions: Vec<DebugAssertResult>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ScrollTestConfig {
    width: Option<u16>,
    height: Option<u16>,
    step: Option<usize>,
    max_steps: Option<usize>,
    padding: Option<usize>,
    diagrams: Option<usize>,
    include_frames: Option<bool>,
    include_paused: Option<bool>,
    diagram: Option<String>,
    diagram_mode: Option<crate::config::DiagramDisplayMode>,
    expect_inline: Option<bool>,
    expect_pane: Option<bool>,
    expect_widget: Option<bool>,
    require_no_anomalies: Option<bool>,
}

#[derive(Debug, Clone)]
pub(super) struct ScrollTestExpectations {
    expect_inline: bool,
    expect_pane: bool,
    expect_widget: bool,
    require_no_anomalies: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ScrollSuiteConfig {
    widths: Option<Vec<u16>>,
    heights: Option<Vec<u16>>,
    diagram_modes: Option<Vec<crate::config::DiagramDisplayMode>>,
    diagrams: Option<usize>,
    step: Option<usize>,
    max_steps: Option<usize>,
    padding: Option<usize>,
    include_frames: Option<bool>,
    include_paused: Option<bool>,
    diagram: Option<String>,
    require_no_anomalies: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct WidgetStabilityConfig {
    width: Option<u16>,
    height: Option<u16>,
    step: Option<usize>,
    max_frames: Option<usize>,
    include_frames: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct SidePanelLatencyConfig {
    width: Option<u16>,
    height: Option<u16>,
    iterations: Option<usize>,
    warmup_iterations: Option<usize>,
    padding: Option<usize>,
    diagrams: Option<usize>,
    include_samples: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct MermaidUiBenchConfig {
    width: Option<u16>,
    height: Option<u16>,
    frames: Option<usize>,
    warmup_frames: Option<usize>,
    padding: Option<usize>,
    diagrams: Option<usize>,
    include_samples: Option<bool>,
    keep_mermaid_cache: Option<bool>,
    sleep_between_frames_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct SidePanelLatencySample {
    iteration: usize,
    direction: &'static str,
    scroll_only: bool,
    latency_ms: f64,
    render_ms: Option<f32>,
    scroll_before: usize,
    scroll_after: usize,
    frame_id_before: Option<u64>,
    frame_id_after: Option<u64>,
    scroll_changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct MermaidUiBenchSample {
    frame: usize,
    frame_ms: f64,
    render_ms: Option<f32>,
    image_regions: usize,
    deferred_pending_after: usize,
    deferred_enqueued: u64,
    deferred_deduped: u64,
    deferred_worker_renders: u64,
    image_state_hits: u64,
    image_state_misses: u64,
    fit_state_reuse_hits: u64,
    fit_protocol_rebuilds: u64,
    viewport_state_reuse_hits: u64,
    viewport_protocol_rebuilds: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct MermaidUiBenchSummary {
    protocol_supported: bool,
    protocol: Option<String>,
    pending_frames: usize,
    protocol_render_frames: usize,
    protocol_rebuild_frames: usize,
    first_worker_render_frame: Option<usize>,
    first_protocol_render_frame: Option<usize>,
    first_deferred_idle_frame: Option<usize>,
    time_to_first_worker_render_ms: Option<f64>,
    time_to_first_protocol_render_ms: Option<f64>,
    time_to_deferred_idle_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DebugEvent {
    at_ms: u64,
    kind: String,
    detail: String,
}

pub(super) struct DebugTrace {
    pub(super) enabled: bool,
    pub(super) started_at: Instant,
    pub(super) events: Vec<DebugEvent>,
}

impl DebugTrace {
    pub(super) fn new() -> Self {
        Self {
            enabled: false,
            started_at: Instant::now(),
            events: Vec::new(),
        }
    }

    pub(super) fn record(&mut self, kind: &str, detail: String) {
        if !self.enabled {
            return;
        }
        let at_ms = self.started_at.elapsed().as_millis() as u64;
        self.events.push(DebugEvent {
            at_ms,
            kind: kind.to_string(),
            detail,
        });
    }
}

mod scroll_state;
pub(super) use scroll_state::ScrollTestState;

#[path = "debug_bench.rs"]
mod debug_bench;
#[path = "debug_cmds.rs"]
mod debug_cmds;
#[path = "debug_profile.rs"]
mod debug_profile;
#[path = "debug_script.rs"]
mod debug_script;
mod presentation;
pub(super) use presentation::*;
