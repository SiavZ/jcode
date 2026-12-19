// Purpose: Retain per-image resize protocols, viewport coordinates and previous draw settings.
// Invariants: Enforce entry and decoded-byte limits while retaining the newest state for progress.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/image_state.rs
// ├── external: ratatui [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// └── crates/jcode-tui-mermaid/src/widget_fit.rs
use super::*;

/// Maximum number of StatefulProtocol entries to keep in IMAGE_STATE.
/// Each entry holds the full decoded+encoded image data and can consume
/// several MB of RAM (e.g. a 1440×1080 RGBA image ≈ 6 MB, plus protocol
/// encoding overhead).  Keeping this bounded prevents unbounded memory
/// growth over long sessions with many diagrams.
///
/// Sized to comfortably cover the viewport plus the look-ahead prefetch band
/// (see `ui_inline_image::prefetch`) so scrolling back through a transcript of
/// inline screenshots reuses warm protocol state instead of re-encoding.
pub(super) const IMAGE_STATE_MAX: usize = 24;
/// Approximate source-pixel budget for `IMAGE_STATE`.
///
/// `ratatui-image::StatefulProtocol` retains the original decoded image in
/// addition to protocol-specific encoded data. A count-only cap therefore lets
/// a handful of 4K screenshots pin hundreds of MiB. The source-pixel budget is
/// intentionally conservative; encoded buffers are extra, so keeping decoded
/// sources below this line keeps the real cache working set bounded too.
pub(super) const IMAGE_STATE_MAX_SOURCE_BYTES: usize = 48 * 1024 * 1024;

/// Image state cache - holds StatefulProtocol for each rendered image
/// Keyed by content hash; source_path guards prevent stale reuse when
/// a higher-resolution PNG for the same hash replaces the old one.
pub(super) static IMAGE_STATE: LazyLock<Mutex<ImageStateCache>> =
    LazyLock::new(|| Mutex::new(ImageStateCache::new()));

/// Last render state for skip-redundant-render optimization
pub(super) static LAST_RENDER: LazyLock<Mutex<HashMap<u64, LastRenderState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// State for a rendered image
pub(super) struct ImageState {
    pub(super) protocol: StatefulProtocol,
    pub(super) source_path: PathBuf,
    /// Exact bytes retained by the protocol's decoded source image before any
    /// protocol-specific encoding overhead.
    pub(super) source_bytes: usize,
    /// The area this was last rendered to (for change detection)
    pub(super) last_area: Option<Rect>,
    /// Resize mode locked at creation time (prevents flickering on scroll)
    pub(super) resize_mode: ResizeMode,
    /// Whether the last render clipped from the top (to show bottom portion)
    pub(super) last_crop_top: bool,
    /// Last viewport parameters (for pan/scroll)
    pub(super) last_viewport: Option<ViewportState>,
}

/// LRU-bounded cache for ImageState entries.
pub(super) struct ImageStateCache {
    pub(super) entries: HashMap<u64, ImageState>,
    order: VecDeque<u64>,
    pub(super) total_source_bytes: usize,
}

impl ImageStateCache {
    pub(super) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            total_source_bytes: 0,
        }
    }

    fn touch(&mut self, hash: u64) {
        if let Some(pos) = self.order.iter().position(|h| *h == hash) {
            self.order.remove(pos);
        }
        self.order.push_back(hash);
    }

    pub(super) fn get_mut(&mut self, hash: u64) -> Option<&mut ImageState> {
        if self.entries.contains_key(&hash) {
            self.touch(hash);
            self.entries.get_mut(&hash)
        } else {
            None
        }
    }

    pub(super) fn get(&self, hash: &u64) -> Option<&ImageState> {
        self.entries.get(hash)
    }

    pub(super) fn insert(&mut self, hash: u64, state: ImageState) {
        if let Some(old) = self.entries.remove(&hash) {
            self.total_source_bytes = self.total_source_bytes.saturating_sub(old.source_bytes);
            if let Some(pos) = self.order.iter().position(|h| *h == hash) {
                self.order.remove(pos);
            }
        }
        self.total_source_bytes = self.total_source_bytes.saturating_add(state.source_bytes);
        self.entries.insert(hash, state);
        self.order.push_back(hash);
        // Keep one oversized image rather than immediately evicting the state
        // that the caller is about to draw and entering a decode/rebuild loop.
        while (self.order.len() > IMAGE_STATE_MAX
            || self.total_source_bytes > IMAGE_STATE_MAX_SOURCE_BYTES)
            && self.order.len() > 1
        {
            if let Some(old) = self.order.pop_front()
                && let Some(old_state) = self.entries.remove(&old)
            {
                self.total_source_bytes = self
                    .total_source_bytes
                    .saturating_sub(old_state.source_bytes);
            }
        }
    }

    pub(super) fn remove(&mut self, hash: &u64) {
        if let Some(old) = self.entries.remove(hash) {
            self.total_source_bytes = self.total_source_bytes.saturating_sub(old.source_bytes);
        }
        if let Some(pos) = self.order.iter().position(|h| h == hash) {
            self.order.remove(pos);
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_source_bytes = 0;
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&u64, &ImageState)> {
        self.entries.iter()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ViewportState {
    pub(super) scroll_x_px: u32,
    pub(super) scroll_y_px: u32,
    pub(super) view_w_px: u32,
    pub(super) view_h_px: u32,
}

/// Resize mode for images - locked at creation time
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeMode {
    Fit,
    Scale,
    Crop,
    Viewport,
    FitViewport,
}

/// Track what was rendered last frame for skip-redundant optimization
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LastRenderState {
    pub(super) area: Rect,
    pub(super) crop_top: bool,
    pub(super) resize_mode: ResizeMode,
}
