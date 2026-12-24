// Purpose: Expose diagram, image and diagnostics APIs and share picker, font and render state.
// Invariants: Serialize rasterization and bound hash-indexed error and redraw bookkeeping.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/distinct_level_tests.rs
// ├── crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/inline_levels.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_model.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// ├── crates/jcode-tui-mermaid/src/svg_size.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── crates/jcode-tui-mermaid/src/widget_fit.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── external: base64 [runtime]
// ├── external: image [runtime]
// ├── external: mermaid-rs-renderer [runtime]
// ├── external: ratatui [runtime]
// ├── external: ratatui-image [runtime]
// ├── external: serde [runtime]
// └── external: usvg [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_link_url_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/placeholders.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/streaming_cache.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-markdown/tests/latex_deferred_resolution.rs
// ├── crates/jcode-tui-markdown/tests/latex_draw_path_latency.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/examples/plan_graph_probe.rs
// ├── crates/jcode-tui-mermaid/examples/swarm_plan_stress.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_svg.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/svg_size.rs
// ├── crates/jcode-tui-mermaid/src/widget_fit.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_cross_width_parity.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_memory_probe.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_pixel_parity.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_resize_probe.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/pane_layout.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/debug_snapshot.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/sizing.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/input_layout.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/fitted_image.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/pane_sizing.rs
// └── crates/jcode-tui/src/tui/ui_tests/diagrams/part_02.rs
#![deny(unsafe_code)]
//! Mermaid diagram rendering for terminal display
//!
//! Renders mermaid diagrams to PNG images, then displays them using
//! ratatui-image which supports Kitty, Sixel, iTerm2, and halfblock protocols.
//! The protocol is auto-detected based on terminal capabilities.
//!
//! ## Optimizations
//! - Adaptive PNG sizing based on terminal dimensions and diagram complexity
//! - Pre-loaded StatefulProtocol during content preparation
//! - Fit mode for small terminals (scales to fit instead of cropping)
//! - Blocking locks for consistent rendering (no frame skipping)
//! - Skip redundant renders when nothing changed
//! - Clear only on render failure, not before every render

use jcode_tui_workspace::color_support::rgb;
#[path = "mermaid_active.rs"]
mod active;
#[path = "mermaid_debug.rs"]
mod debug_support;
#[path = "mermaid_svg.rs"]
mod svg;
use base64::Engine as _;
use image::DynamicImage;
use image::GenericImageView;
#[cfg(feature = "renderer")]
use mermaid_rs_renderer::{
    config::{LayoutConfig, RenderConfig},
    layout::{Layout, compute_layout},
    parser::parse_mermaid,
    theme::Theme,
};
use ratatui::prelude::*;
use ratatui::widgets::StatefulWidget;
use ratatui_image::{
    CropOptions, Resize, ResizeEncodeRender, StatefulImage,
    picker::{Picker, ProtocolType, cap_parser::Parser},
    protocol::{ImageSource, StatefulProtocol, StatefulProtocolType, sixel::Sixel},
};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque, hash_map::Entry};
use std::fs;
use std::hash::{Hash as _, Hasher};
use std::panic;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, mpsc};
use std::time::Instant;

mod render_profile;
use render_profile::{RenderProfile, current_render_profile};
pub use render_profile::{
    current_preferred_aspect_ratio_bucket, preferred_aspect_ratio_bucket,
    with_preferred_aspect_ratio,
};

#[derive(Debug, Clone)]
pub struct DiagramInfo {
    /// Hash for mermaid cache lookup
    pub hash: u64,
    /// Original PNG width
    pub width: u32,
    /// Original PNG height
    pub height: u32,
    /// Optional label/title
    pub label: Option<String>,
}

mod hooks;
pub use hooks::{
    ProcessMemorySnapshot, set_log_hooks, set_memory_snapshot_hook, set_render_completed_hook,
};
use hooks::{
    log_info, log_warn, notify_render_completed, panic_payload_to_string, process_memory_snapshot,
};

pub use active::{
    active_diagram_count, clear_active_diagrams, clear_streaming_preview_diagram,
    get_active_diagrams, register_active_diagram, restore_active_diagrams,
    set_streaming_preview_diagram, snapshot_active_diagrams,
};

#[path = "mermaid_model.rs"]
mod model;
pub use model::{
    DiagramBlock, DiagramCacheKey, DiagramId, DiagramOrigin, DiagramRenderProfile,
    DiagramRenderRequest, MermaidTheme, RenderArtifact, RenderError, RenderMode, RenderPriority,
    RenderStatus, RenderTarget, normalize_aspect_ratio,
};

#[path = "render_pipeline.rs"]
mod cache_render;
#[path = "mermaid_content.rs"]
mod content_render;
#[path = "mermaid_inline.rs"]
mod inline_image;
#[path = "mermaid_kitty_classic.rs"]
mod kitty_classic;
#[path = "mermaid_runtime.rs"]
mod runtime;
#[path = "pinned_viewport.rs"]
mod viewport_render;
#[path = "mermaid_widget.rs"]
mod widget_render;

mod deferred;
#[path = "mermaid_cache_render.rs"]
mod diagram_cache;
mod geometry;
mod image_registration;
mod image_source;
mod image_state;
mod inline_fit;
mod inline_levels;
mod kitty_placeholders;
mod kitty_state;
#[path = "mermaid_viewport.rs"]
mod kitty_transmit;
mod layout_cache;
mod metrics;
mod protocol;
mod render_files;
mod source_cache;
mod svg_size;
mod widget_draw;
mod widget_fit;

use deferred::{PENDING_RENDER_REQUESTS, bump_deferred_render_epoch};
use diagram_cache::{CachedDiagram, RENDER_CACHE, RENDER_CACHE_MAX, RENDER_WIDTH_BUCKET_CELLS};
use image_source::*;
use image_state::*;
use inline_levels::{mermaid_inline_expand_level, remember_mermaid_source};
use kitty_placeholders::{can_use_kitty_virtual_viewport, render_kitty_virtual_viewport};
use kitty_state::*;
use kitty_transmit::{
    ensure_kitty_fit_state, ensure_kitty_viewport_state, take_kitty_delete_payloads,
};
use layout_cache::{LAYOUT_CACHE_MAX, clear_layout_cache, layout_cache_usage};
use metrics::MERMAID_DEBUG;
use render_files::{
    CACHE_MAX_AGE_SECS, CACHE_MAX_SIZE_BYTES, get_cached_diagram, get_cached_diagram_for_profile,
    get_cached_diagram_in_memory, get_cached_diagram_prefer_width,
};
use source_cache::*;
use svg_size::render_size_backend;
use widget_draw::*;

pub use cache_render::{
    RenderResult, is_mermaid_lang, render_mermaid, render_mermaid_sized, render_mermaid_untracked,
};
pub use content_render::{
    MermaidContent, TERMINAL_IMAGE_FALLBACK_NOTE, diagram_placeholder_lines, error_to_lines,
    estimate_image_height, image_widget_placeholder_markdown, inline_image_placeholder_lines,
    parse_image_placeholder, parse_inline_image_placeholder, result_to_content, result_to_lines,
    text_image_fallback_note_line, write_video_export_marker,
};
pub use deferred::{
    debug_bump_deferred_render_epoch_for_tests, deferred_render_epoch,
    notify_deferred_render_completed, render_mermaid_deferred,
    render_mermaid_deferred_with_registration, render_mermaid_deferred_with_stream_scope,
};
pub use geometry::{
    INLINE_DIAGRAM_MAX_ROWS, INLINE_FIT_MIN_ROWS, inline_fit_geometry,
    inline_fit_geometry_upscaled, inline_transcript_aspect_goal,
    inline_transcript_aspect_goal_with_font, transcript_preferred_aspect_ratio,
    transcript_preferred_aspect_ratio_with_font,
};
pub use inline_levels::{
    mermaid_inline_expand_epoch, mermaid_source_for_hash, next_distinct_mermaid_inline_level,
    register_inline_level_geometries, set_mermaid_inline_expand_level,
    step_distinct_mermaid_inline_level,
};
pub use metrics::{
    ImageScrollBenchmark, MermaidCacheEntry, MermaidDebugStats, MermaidDebugStatsDelta,
    MermaidFlickerBenchmark, MermaidMemoryBenchmark, MermaidMemoryProfile, MermaidTimingSummary,
};
pub use render_files::{evict_old_cache, evict_render_cache_for_content, get_cached_path};
#[cfg(feature = "renderer")]
pub use svg_size::terminal_theme;

pub use inline_image::{
    inline_image_dims, inline_image_id, inline_image_is_materialized, materialize_inline_image,
    materialize_inline_image_by_id, rediscover_inline_image,
};
pub use kitty_classic::{
    begin_terminal_image_frame, finish_terminal_image_frame, with_image_frame_offset,
};
pub use runtime::force_test_kitty_picker;

pub use image_registration::{
    error_lines_for, get_cached_png, rediscover_external_image, register_external_image,
    register_inline_image, register_markdown_image, register_markdown_image_with_dims,
};
pub use inline_fit::{
    InlineFitReadiness, inline_fit_readiness, prewarm_inline_fit_state,
    render_image_widget_fit_stable,
};
pub use runtime::{
    get_font_size, image_protocol_available, init_picker, is_video_export_mode,
    native_image_protocol_available, protocol_type, set_video_export_mode,
    uses_text_image_fallback, with_image_protocol_override,
};
pub use viewport_render::{render_image_widget_viewport, render_image_widget_viewport_precise};
pub use widget_draw::invalidate_render_state;
pub use widget_fit::{render_image_widget_fit, render_image_widget_scale};
pub use widget_render::render_image_widget;

#[cfg(test)]
use cache_render::calculate_render_size;

/// Render Mermaid source images slightly denser than the immediate terminal-pixel
/// target so the terminal image protocol scales down from a sharper PNG without
/// making SVG-to-PNG rasterization dominate interactive frames.
const RENDER_SUPERSAMPLE: f64 = 1.1;
const DEFAULT_RENDER_WIDTH: u32 = 2400;
const DEFAULT_RENDER_HEIGHT: u32 = 1800;
const DEFAULT_PICKER_FONT_SIZE: (u16, u16) = (8, 16);

/// When true, mermaid placeholders include image hashes even without a
/// terminal image protocol (used by the video export pipeline so it can
/// embed cached PNGs into the SVG frames).
static VIDEO_EXPORT_MODE: AtomicBool = AtomicBool::new(false);

/// Global picker for terminal capability detection
/// Initialized once on first use
static PICKER: OnceLock<Option<Picker>> = OnceLock::new();

/// Whether the current tmux client can parse and retain sixel images itself.
static TMUX_NATIVE_SIXEL: OnceLock<bool> = OnceLock::new();

/// Track whether cache eviction has run
static CACHE_EVICTED: OnceLock<()> = OnceLock::new();

#[cfg(test)]
#[path = "distinct_level_tests.rs"]
mod distinct_level_tests;

/// Count of `path.exists()`/`read_dir` filesystem stat syscalls performed by
/// the render-cache lookup paths. The inline-image scroll hot path used to pay
/// one of these per visible (and prefetched) image *per frame*, so this counter
/// makes that cost observable to the image-scroll benchmark and regression tests.
static CACHE_STAT_SYSCALLS: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(crate) fn record_cache_stat_syscall() {
    CACHE_STAT_SYSCALLS.fetch_add(1, Ordering::Relaxed);
}

/// Total filesystem stat syscalls performed by the render-cache lookups so far.
pub fn cache_stat_syscalls() -> u64 {
    CACHE_STAT_SYSCALLS.load(Ordering::Relaxed)
}

static SVG_FONT_DB_PREWARM_STARTED: OnceLock<()> = OnceLock::new();

/// Serialize the actual Mermaid parse/layout/png pipeline.
///
/// The render path temporarily swaps the panic hook around the renderer for
/// defense-in-depth, so we keep only one active render at a time. This also
/// prevents duplicate expensive work when a background streaming render and a
/// foreground final render race for the same diagram.
#[cfg(feature = "renderer")]
static RENDER_WORK_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Reuse a loaded system font database across Mermaid PNG renders.
/// Loading fonts dominates part of the cold PNG stage if done per render.
static SVG_FONT_DB: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// Render errors for lazy mermaid diagrams (hash -> error message)
static RENDER_ERRORS: LazyLock<Mutex<HashMap<u64, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Cap for the LAST_RENDER / RENDER_ERRORS bookkeeping maps. Entries are tiny,
/// but both maps are keyed by content hash and previously grew without bound
/// over a long session. On overflow the map is simply cleared: LAST_RENDER only
/// powers a skipped-render stat, and a cleared RENDER_ERRORS entry just means
/// one failed diagram re-renders (and re-fails) once more.
pub(crate) const RENDER_BOOKKEEPING_MAX: usize = 1024;

/// Insert into a bounded bookkeeping map, clearing it if it would exceed
/// [`RENDER_BOOKKEEPING_MAX`] distinct keys.
pub(crate) fn bounded_bookkeeping_insert<V>(map: &mut HashMap<u64, V>, hash: u64, value: V) {
    if map.len() >= RENDER_BOOKKEEPING_MAX && !map.contains_key(&hash) {
        map.clear();
    }
    map.insert(hash, value);
}

/// Prevent unbounded growth when a long session contains many unique diagrams.
const ACTIVE_DIAGRAMS_MAX: usize = 128;

mod debug;

pub use debug_support::{
    debug_cache, debug_memory_profile, debug_stats, debug_stats_json, reset_debug_stats,
};
mod benchmarks;
pub use benchmarks::{
    debug_flicker_benchmark, debug_image_scroll_benchmark, debug_memory_benchmark,
};
pub use debug::{
    ImageStateInfo, ScrollFrameInfo, ScrollTestResult, TestRenderResult, clear_cache,
    debug_image_state, debug_render, debug_test_render, debug_test_resize_stability,
    debug_test_scroll,
};

fn hash_content(content: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;

    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    hasher.finish()
}

#[path = "kitty_cleanup.rs"]
mod kitty_cleanup;
pub use kitty_cleanup::{
    clear_image_state, render_pending_terminal_image_cleanup, take_terminal_image_cleanup_payload,
};

#[cfg(test)]
static IMAGE_TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
#[path = "mermaid_tests.rs"]
mod tests;
