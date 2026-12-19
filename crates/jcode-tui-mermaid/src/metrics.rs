// Purpose: Define serializable render counters, timings, cache summaries and benchmark results.
// Invariants: Keep counter deltas, optional measurements and current memory estimates independently observable.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/metrics.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// └── crates/jcode-tui-mermaid/src/widget_fit.rs
use super::{LazyLock, Mutex, Serialize};

/// Debug stats for mermaid rendering
#[derive(Debug, Clone, Default, Serialize)]
pub struct MermaidDebugStats {
    pub total_requests: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    /// Layout-tier cache hits: the PNG cache missed but the computed layout
    /// was reused, so only SVG+PNG rasterization ran (no parse/compute_layout).
    pub layout_cache_hits: u64,
    /// Layout-tier cache misses: full parse + compute_layout executed.
    pub layout_cache_misses: u64,
    pub deferred_enqueued: u64,
    pub deferred_deduped: u64,
    pub deferred_superseded: u64,
    pub deferred_worker_renders: u64,
    pub deferred_worker_skips: u64,
    pub deferred_epoch_bumps: u64,
    pub render_success: u64,
    pub render_errors: u64,
    pub last_render_ms: Option<f32>,
    pub last_parse_ms: Option<f32>,
    pub last_layout_ms: Option<f32>,
    pub last_svg_ms: Option<f32>,
    pub last_png_ms: Option<f32>,
    pub last_error: Option<String>,
    pub last_hash: Option<String>,
    pub last_nodes: Option<usize>,
    pub last_edges: Option<usize>,
    pub last_content_len: Option<usize>,
    pub image_state_hits: u64,
    pub image_state_misses: u64,
    pub skipped_renders: u64,
    pub fit_state_reuse_hits: u64,
    pub fit_protocol_rebuilds: u64,
    pub viewport_state_reuse_hits: u64,
    pub viewport_protocol_rebuilds: u64,
    pub clear_operations: u64,
    pub last_image_render_ms: Option<f32>,
    pub cache_entries: usize,
    pub cache_dir: Option<String>,
    pub protocol: Option<String>,
    pub render_size_backend: &'static str,
    pub last_png_width: Option<u32>,
    pub last_png_height: Option<u32>,
    pub last_measured_width: Option<u32>,
    pub last_measured_height: Option<u32>,
    pub last_viewbox_width: Option<u32>,
    pub last_viewbox_height: Option<u32>,
    pub last_target_width: Option<u32>,
    pub last_target_height: Option<u32>,
    pub deferred_pending: usize,
    pub deferred_epoch: u64,
    /// Layout-tier cache resident entries (see `layout_cache_hits`).
    pub layout_cache_entries: usize,
    pub layout_cache_limit: usize,
    /// Approximate resident bytes held by cached layouts.
    pub layout_cache_approx_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub(super) struct MermaidDebugState {
    pub(super) stats: MermaidDebugStats,
}

pub(super) static MERMAID_DEBUG: LazyLock<Mutex<MermaidDebugState>> =
    LazyLock::new(|| Mutex::new(MermaidDebugState::default()));

#[derive(Debug, Clone, Serialize)]
pub struct MermaidCacheEntry {
    pub hash: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MermaidMemoryProfile {
    /// Resident set size for the current process (if available from OS).
    pub process_rss_bytes: Option<u64>,
    /// Peak resident set size for the current process (if available from OS).
    pub process_peak_rss_bytes: Option<u64>,
    /// Virtual memory size for the current process (if available from OS).
    pub process_virtual_bytes: Option<u64>,
    /// Number of render-cache entries currently resident in memory.
    pub render_cache_entries: usize,
    pub render_cache_limit: usize,
    /// Rough in-memory size of render-cache metadata (paths + structs), not image bytes.
    pub render_cache_metadata_estimate_bytes: u64,
    /// Number of image protocol states currently cached.
    pub image_state_entries: usize,
    pub image_state_limit: usize,
    /// Maximum decoded source bytes retained by image protocol states.
    pub image_state_source_limit_bytes: usize,
    /// Lower-bound estimate for image protocol buffers (derived from source PNG dimensions).
    pub image_state_protocol_min_estimate_bytes: u64,
    /// Number of decoded source images cached for viewport panning.
    pub source_cache_entries: usize,
    pub source_cache_limit: usize,
    /// Maximum exact decoded bytes retained by the source-image cache.
    pub source_cache_limit_bytes: usize,
    /// Estimated decoded source image bytes (RGBA estimate).
    pub source_cache_decoded_estimate_bytes: u64,
    /// Number of non-Kitty sources pre-scaled to inline placeholder geometry.
    pub fitted_source_cache_entries: usize,
    pub fitted_source_cache_limit: usize,
    pub fitted_source_cache_limit_bytes: usize,
    /// Exact decoded bytes held by pre-scaled non-Kitty sources.
    pub fitted_source_cache_decoded_bytes: u64,
    /// Kitty virtual-placement states and exact not-yet-drawn transmit bytes.
    pub kitty_viewport_state_entries: usize,
    pub kitty_viewport_state_limit: usize,
    pub kitty_pending_transmit_bytes: u64,
    pub kitty_pending_transmit_limit_bytes: usize,
    /// Number of active diagrams in the pinned-diagram list.
    pub active_diagrams: usize,
    pub active_diagrams_limit: usize,
    /// On-disk cache size under the mermaid cache directory.
    pub cache_disk_png_files: usize,
    pub cache_disk_png_bytes: u64,
    pub cache_disk_limit_bytes: u64,
    pub cache_disk_max_age_secs: u64,
    /// Mermaid-specific working set estimate (cache metadata + protocol floor + decoded source).
    pub mermaid_working_set_estimate_bytes: u64,
    /// Number of computed layouts cached in the layout tier.
    pub layout_cache_entries: usize,
    pub layout_cache_limit: usize,
    /// Approximate resident bytes held by cached layouts (nodes+edges+labels walk).
    pub layout_cache_approx_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MermaidMemoryBenchmark {
    pub iterations: usize,
    pub errors: usize,
    pub before: MermaidMemoryProfile,
    pub after: MermaidMemoryProfile,
    pub rss_delta_bytes: Option<i64>,
    pub working_set_delta_bytes: i64,
    pub peak_rss_bytes: Option<u64>,
    pub peak_working_set_estimate_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MermaidTimingSummary {
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct MermaidFlickerBenchmark {
    pub protocol_supported: bool,
    pub protocol: Option<String>,
    pub steps: usize,
    pub changed_viewports: usize,
    pub fit_frames: usize,
    pub viewport_frames: usize,
    pub fit_timing: MermaidTimingSummary,
    pub viewport_timing: MermaidTimingSummary,
    pub deltas: MermaidDebugStatsDelta,
    pub viewport_protocol_rebuild_rate: f64,
    pub fit_protocol_rebuild_rate: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageScrollBenchmark {
    /// Protocol the benchmark ran against (e.g. "Kitty").
    pub protocol: Option<String>,
    /// Number of distinct inline images in the simulated transcript.
    pub images: usize,
    /// Number of simulated scroll frames.
    pub frames: usize,
    /// Images visible per frame (drives the per-frame draw cost).
    pub visible_per_frame: usize,
    /// Per-frame UI-thread wall time across the scroll (ms).
    pub frame_timing: MermaidTimingSummary,
    /// Filesystem stat syscalls performed by render-cache lookups during the
    /// scroll (the cost this benchmark was built to catch). Steady-state
    /// scrolling should approach zero.
    pub cache_stat_syscalls: u64,
    /// Stat syscalls per rendered frame (cache_stat_syscalls / frames).
    pub cache_stat_syscalls_per_frame: f64,
    /// Frames where a visible image was not yet warm, so the UI thread skipped
    /// the draw and scheduled an off-thread prewarm (the "blank then pop" hitch
    /// the look-ahead prefetch is meant to eliminate).
    pub visible_draw_skips: u64,
    /// Kitty fit-state rebuilds during the scroll (decode + scale + transmit).
    /// Steady-state re-scrolling within the cache working set should be zero.
    pub fit_protocol_rebuilds: u64,
    /// Cheap fit-state reuse hits during the scroll.
    pub fit_state_reuse_hits: u64,
    /// Exact decoded source bytes retained by cached protocol states.
    pub retained_image_state_source_bytes: u64,
    /// Exact decoded bytes retained by full source images after the benchmark.
    pub retained_source_cache_decoded_bytes: u64,
    /// Exact decoded bytes retained by pre-scaled non-Kitty sources.
    pub retained_fitted_source_decoded_bytes: u64,
    /// Lower-bound total for Mermaid/image-owned memory after the benchmark.
    pub retained_working_set_estimate_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MermaidDebugStatsDelta {
    pub image_state_hits: u64,
    pub image_state_misses: u64,
    pub skipped_renders: u64,
    pub fit_state_reuse_hits: u64,
    pub fit_protocol_rebuilds: u64,
    pub viewport_state_reuse_hits: u64,
    pub viewport_protocol_rebuilds: u64,
    pub clear_operations: u64,
}
