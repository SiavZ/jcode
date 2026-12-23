// Purpose: Keep pinned page geometry, render caches and live diagnostics together.
// Invariants: Markdown and layout caches use distinct keys. Tests isolate both caches and diagnostics per thread.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_memory.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/image_paths.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_mermaid_debug.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_selection.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_table.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_utils.rs
// ├── crates/jcode-tui/src/tui/ui_theme.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_memory.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_mermaid_debug.rs
// └── crates/jcode-tui/src/tui/ui_pinned_tests.rs
use super::*;
#[path = "ui_pinned/cache_memory.rs"]
mod cache_memory;
#[path = "ui_pinned/draw.rs"]
mod panel_draw;
#[path = "ui_pinned/render.rs"]
mod panel_render;
pub(crate) use cache_memory::debug_memory_profile;
pub(super) use panel_draw::draw_side_panel_markdown;
pub(crate) use panel_render::prewarm_focused_side_panel;
#[cfg(test)]
use panel_render::render_side_panel_markdown_cached;
use panel_render::{
    render_side_panel_markdown_cached_with_zoom,
    render_side_panel_markdown_cached_with_zoom_and_profile_area,
};

#[path = "ui_pinned_table.rs"]
mod ui_pinned_table;
use ui_pinned_table::is_rendered_table_line;

#[path = "ui_pinned_layout.rs"]
mod layout_support;
#[path = "ui_pinned_utils.rs"]
mod util_support;
use crate::tui::mermaid;
#[cfg(test)]
use layout_support::{clamp_side_panel_image_rows, estimate_side_panel_image_rows_with_font};
use layout_support::{
    estimate_side_panel_image_layout, estimate_side_panel_image_layout_with_font,
    fit_image_area_with_font, plan_fit_image_render, scaled_image_rows,
    side_panel_viewport_scroll_x,
};
#[cfg(test)]
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use util_support::{estimate_side_panel_pane_area, lru_touch, side_panel_content_signature};

const SIDE_PANEL_HEADER_HEIGHT: u16 = 1;

fn side_panel_border_style(focused: bool) -> Style {
    let border_color = if focused { tool_color() } else { dim_color() };
    Style::default().fg(border_color)
}

fn side_panel_inner(area: Rect) -> Rect {
    ratatui::widgets::Block::default()
        .borders(ratatui::widgets::Borders::LEFT)
        .inner(area)
}

fn side_panel_content_area(area: Rect) -> Option<Rect> {
    let inner = side_panel_inner(area);
    if inner.width == 0 || inner.height <= SIDE_PANEL_HEADER_HEIGHT {
        return None;
    }

    Some(Rect {
        x: inner.x,
        y: inner.y + SIDE_PANEL_HEADER_HEIGHT,
        width: inner.width,
        height: inner.height - SIDE_PANEL_HEADER_HEIGHT,
    })
}

fn side_panel_content_may_contain_mermaid(content: &str) -> bool {
    content.lines().any(|line| {
        line.trim_start()
            .strip_prefix("```")
            .map(|lang| mermaid::is_mermaid_lang(lang.trim()))
            .unwrap_or(false)
    })
}

fn side_panel_mermaid_preferred_aspect_ratio(
    page: &crate::side_panel::SidePanelPage,
    inner: Rect,
    has_protocol: bool,
) -> Option<f32> {
    if !has_protocol || !side_panel_content_may_contain_mermaid(&page.content) {
        return None;
    }
    super::diagram_pane::content_area_preferred_aspect_ratio(inner)
}

fn side_panel_mermaid_profile_area(inner: Rect, reserve_native_scrollbar: bool) -> Rect {
    if reserve_native_scrollbar && inner.width > 1 {
        Rect {
            width: inner.width - 1,
            ..inner
        }
    } else {
        inner
    }
}

#[path = "ui_pinned_selection.rs"]
mod selection_support;
use selection_support::apply_side_selection_highlight;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SidePanelMarkdownKey {
    page_id: String,
    content_signature: u64,
    inner_width: u16,
    has_protocol: bool,
    centered: bool,
    show_link_urls: bool,
    mermaid_epoch: u64,
    mermaid_aspect_bucket: Option<u16>,
}

#[derive(Default)]
struct SidePanelMarkdownCacheState {
    entries: HashMap<SidePanelMarkdownKey, RenderedSidePanelMarkdown>,
    order: VecDeque<SidePanelMarkdownKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SidePanelRenderKey {
    page_id: String,
    content_signature: u64,
    inner_width: u16,
    inner_height: u16,
    has_protocol: bool,
    centered: bool,
    show_link_urls: bool,
    image_zoom_percent: u8,
    mermaid_epoch: u64,
    mermaid_aspect_bucket: Option<u16>,
}

#[derive(Default)]
struct SidePanelRenderCacheState {
    entries: HashMap<SidePanelRenderKey, RenderedSidePanelCache>,
    order: VecDeque<SidePanelRenderKey>,
}

#[test]
fn side_panel_cache_keys_include_link_url_visibility() {
    let markdown_key = SidePanelMarkdownKey {
        page_id: "links".into(),
        content_signature: 1,
        inner_width: 40,
        has_protocol: false,
        centered: false,
        show_link_urls: false,
        mermaid_epoch: 0,
        mermaid_aspect_bucket: None,
    };
    let expanded_markdown_key = SidePanelMarkdownKey {
        show_link_urls: true,
        ..markdown_key.clone()
    };
    assert_ne!(markdown_key, expanded_markdown_key);

    let render_key = SidePanelRenderKey {
        page_id: markdown_key.page_id,
        content_signature: markdown_key.content_signature,
        inner_width: markdown_key.inner_width,
        inner_height: 20,
        has_protocol: markdown_key.has_protocol,
        centered: markdown_key.centered,
        show_link_urls: false,
        image_zoom_percent: 100,
        mermaid_epoch: markdown_key.mermaid_epoch,
        mermaid_aspect_bucket: markdown_key.mermaid_aspect_bucket,
    };
    let expanded_render_key = SidePanelRenderKey {
        show_link_urls: true,
        ..render_key.clone()
    };
    assert_ne!(render_key, expanded_render_key);
}

#[path = "ui_pinned_mermaid_debug.rs"]
mod mermaid_debug_support;
pub use mermaid_debug_support::{
    SidePanelDebugStats, SidePanelLiveDebugSnapshot, SidePanelMermaidProbe,
    SidePanelMermaidProbeRect, SidePanelVisibleMermaidDebug, debug_probe_side_panel_mermaid,
};
use mermaid_debug_support::{build_side_panel_mermaid_probe_from_image, probe_rect};

#[derive(Default)]
struct SidePanelDebugState {
    stats: SidePanelDebugStats,
    live_snapshot: Option<SidePanelLiveDebugSnapshot>,
}

#[derive(Clone)]
struct RenderedSidePanelMarkdown {
    rendered_markdown: Vec<Line<'static>>,
    placeholder_hashes: Vec<Option<u64>>,
    has_following_content_after: Vec<bool>,
}

#[derive(Clone)]
struct RenderedSidePanelCache {
    lines: Vec<Line<'static>>,
    wrapped_plain_lines: std::sync::Arc<Vec<String>>,
    wrapped_copy_offsets: std::sync::Arc<Vec<usize>>,
    raw_plain_lines: std::sync::Arc<Vec<String>>,
    wrapped_line_map: std::sync::Arc<Vec<WrappedLineMap>>,
    left_margins: Vec<u16>,
    image_placements: Vec<SidePanelImagePlacement>,
    has_scrollable_images: bool,
}

#[derive(Clone)]
struct SidePanelImagePlacement {
    after_text_line: usize,
    hash: u64,
    rows: u16,
    render_mode: SidePanelImageRenderMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidePanelImageRenderMode {
    Fit,
    ScrollableViewport { zoom_percent: u16 },
}

impl SidePanelImageRenderMode {
    fn is_scrollable(self) -> bool {
        matches!(self, Self::ScrollableViewport { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SidePanelImageLayout {
    rows: u16,
    render_mode: SidePanelImageRenderMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FitImageRenderPlan {
    Full {
        area: Rect,
    },
    ClippedViewport {
        area: Rect,
        scroll_y: i32,
        zoom_percent: u8,
    },
}

const SIDE_PANEL_INLINE_IMAGE_MIN_ROWS: u16 = 4;
const SIDE_PANEL_INLINE_IMAGE_MIN_ZOOM_PERCENT: u16 = 70;

#[cfg(not(test))]
static SIDE_PANEL_MARKDOWN_CACHE: OnceLock<Mutex<SidePanelMarkdownCacheState>> = OnceLock::new();
#[cfg(not(test))]
static SIDE_PANEL_RENDER_CACHE: OnceLock<Mutex<SidePanelRenderCacheState>> = OnceLock::new();
#[cfg(not(test))]
static SIDE_PANEL_DEBUG: OnceLock<Mutex<SidePanelDebugState>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_SIDE_PANEL_MARKDOWN_CACHE: RefCell<SidePanelMarkdownCacheState> = RefCell::new(SidePanelMarkdownCacheState::default());
    static TEST_SIDE_PANEL_RENDER_CACHE: RefCell<SidePanelRenderCacheState> = RefCell::new(SidePanelRenderCacheState::default());
    static TEST_SIDE_PANEL_DEBUG: RefCell<SidePanelDebugState> = RefCell::new(SidePanelDebugState::default());
}

const SIDE_PANEL_MARKDOWN_CACHE_LIMIT: usize = 12;
const SIDE_PANEL_RENDER_CACHE_LIMIT: usize = 12;

#[cfg(not(test))]
fn side_panel_markdown_cache() -> &'static Mutex<SidePanelMarkdownCacheState> {
    SIDE_PANEL_MARKDOWN_CACHE.get_or_init(|| Mutex::new(SidePanelMarkdownCacheState::default()))
}

#[cfg(not(test))]
fn side_panel_render_cache() -> &'static Mutex<SidePanelRenderCacheState> {
    SIDE_PANEL_RENDER_CACHE.get_or_init(|| Mutex::new(SidePanelRenderCacheState::default()))
}

#[cfg(not(test))]
fn side_panel_debug() -> &'static Mutex<SidePanelDebugState> {
    SIDE_PANEL_DEBUG.get_or_init(|| Mutex::new(SidePanelDebugState::default()))
}

fn with_side_panel_markdown_cache<R>(f: impl FnOnce(&SidePanelMarkdownCacheState) -> R) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_MARKDOWN_CACHE.with(|state| f(&state.borrow()));
    }
    #[cfg(not(test))]
    {
        let state = side_panel_markdown_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&state)
    }
}

fn with_side_panel_markdown_cache_mut<R>(
    f: impl FnOnce(&mut SidePanelMarkdownCacheState) -> R,
) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_MARKDOWN_CACHE.with(|state| f(&mut state.borrow_mut()));
    }
    #[cfg(not(test))]
    {
        let mut state = side_panel_markdown_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut state)
    }
}

fn with_side_panel_render_cache<R>(f: impl FnOnce(&SidePanelRenderCacheState) -> R) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_RENDER_CACHE.with(|state| f(&state.borrow()));
    }
    #[cfg(not(test))]
    {
        let state = side_panel_render_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&state)
    }
}

fn with_side_panel_render_cache_mut<R>(f: impl FnOnce(&mut SidePanelRenderCacheState) -> R) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_RENDER_CACHE.with(|state| f(&mut state.borrow_mut()));
    }
    #[cfg(not(test))]
    {
        let mut state = side_panel_render_cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut state)
    }
}

fn with_side_panel_debug<R>(f: impl FnOnce(&SidePanelDebugState) -> R) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_DEBUG.with(|state| f(&state.borrow()));
    }
    #[cfg(not(test))]
    {
        let state = side_panel_debug()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&state)
    }
}

fn with_side_panel_debug_mut<R>(f: impl FnOnce(&mut SidePanelDebugState) -> R) -> R {
    #[cfg(test)]
    {
        return TEST_SIDE_PANEL_DEBUG.with(|state| f(&mut state.borrow_mut()));
    }
    #[cfg(not(test))]
    {
        let mut state = side_panel_debug()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut state)
    }
}

pub(crate) fn side_panel_debug_stats() -> SidePanelDebugStats {
    let mut stats = with_side_panel_debug(|state| state.stats.clone());
    stats.markdown_cache_entries = with_side_panel_markdown_cache(|cache| cache.entries.len());
    stats.render_cache_entries = with_side_panel_render_cache(|cache| cache.entries.len());
    stats
}

pub(crate) fn side_panel_debug_json() -> Option<serde_json::Value> {
    let stats = side_panel_debug_stats();
    let live_snapshot = with_side_panel_debug(|state| state.live_snapshot.clone());
    serde_json::to_value(serde_json::json!({
        "stats": stats,
        "live": live_snapshot,
    }))
    .ok()
}

pub(crate) fn clear_side_panel_debug_snapshot() {
    with_side_panel_debug_mut(|debug| {
        debug.live_snapshot = None;
    });
}

pub(crate) fn reset_side_panel_debug_stats() {
    with_side_panel_debug_mut(|debug| {
        debug.stats = SidePanelDebugStats::default();
        debug.live_snapshot = None;
    });
}

pub(crate) fn clear_side_panel_render_caches() {
    with_side_panel_markdown_cache_mut(|cache| {
        *cache = SidePanelMarkdownCacheState::default();
    });
    with_side_panel_render_cache_mut(|cache| {
        *cache = SidePanelRenderCacheState::default();
    });
}

#[path = "ui_pinned/image_paths.rs"]
mod image_paths;
use image_paths::markdown_image_line_to_placeholder;
use image_paths::wrap_side_panel_markdown_lines;

#[cfg(test)]
#[path = "ui_pinned_tests.rs"]
mod tests;
