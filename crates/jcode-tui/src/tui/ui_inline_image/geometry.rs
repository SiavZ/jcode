// Purpose: Compute image rows and columns for each expand level.
// Invariants: Anchored geometry does not depend on the viewport, so scrolling never changes the layout.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── crates/jcode-tui/src/tui/render_state.rs
use crate::tui::mermaid;

/// One image to render inline, resolved from a `RenderedImage`.
#[derive(Clone)]
pub(crate) struct InlineImageItem {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub label: String,
    pub uses_text_fallback: bool,
    pub collapsed_by_default: bool,
}

/// Cap an inline image at this fraction of the chat viewport height so a tall
/// image cannot push the rest of the transcript off-screen.
pub(super) const MAX_VIEWPORT_FRACTION_PERCENT: u16 = 55;

/// Never shrink an inline image below this many rows.
pub(super) const MIN_IMAGE_ROWS: u16 = 3;

/// Fixed row cap for images anchored inside the transcript body. The body is
/// prepared and cached independently of the viewport height, so anchored
/// placeholder geometry must not depend on it; a fixed cap keeps tall
/// screenshots from dominating the flow while staying resize-stable.
pub(super) const ANCHORED_MAX_ROWS: u16 = 16;

/// Discrete per-image expand levels. Clicking the `expand` badge cycles an
/// image through these caps. The caps are *fixed row counts* (not a fraction of
/// the viewport) on purpose: anchored placeholder geometry feeds the body cache
/// which is keyed by width only, so the expand level must stay viewport
/// independent or it would break that invariant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ImageExpandLevel {
    /// Default fit-to-flow size (`ANCHORED_MAX_ROWS`).
    #[default]
    Fit,
    /// Roughly 2.5x taller, for a closer look without leaving the transcript.
    Large,
    /// Effectively uncapped height: tall enough that virtually every image is
    /// width-bound, i.e. rendered at the largest size the chat pane allows.
    Full,
}

impl ImageExpandLevel {
    /// Next level in the click cycle (Fit -> Large -> Full -> Fit).
    ///
    /// Production now skips duplicate sizes via `navigation.rs`, so this is
    /// only exercised by tests documenting the base cycle.
    #[cfg(test)]
    pub(crate) fn next(self) -> Self {
        match self {
            ImageExpandLevel::Fit => ImageExpandLevel::Large,
            ImageExpandLevel::Large => ImageExpandLevel::Full,
            ImageExpandLevel::Full => ImageExpandLevel::Fit,
        }
    }

    pub(crate) fn from_index(index: u8) -> Self {
        match index {
            1 => Self::Large,
            2 => Self::Full,
            _ => Self::Fit,
        }
    }

    /// Anchored row cap for this level. Stays viewport independent so the
    /// width-keyed body cache remains valid across resizes. The `Full` cap is
    /// bounded by kitty's virtual-placement row limit (296 diacritic slots),
    /// with margin, so stable fit rendering keeps working at every level.
    pub(super) fn anchored_cap_rows(self) -> u16 {
        match self {
            ImageExpandLevel::Fit => ANCHORED_MAX_ROWS,
            ImageExpandLevel::Large => 40,
            ImageExpandLevel::Full => 200,
        }
    }
}

/// Resolve the expand level for an image id. Implemented by `App` so the lookup
/// stays close to the persisted/live state, while this module owns the geometry.
pub(crate) trait ImageExpandLevels {
    fn expand_level(&self, id: u64) -> ImageExpandLevel;
}

/// A levels source that reports every image as `Fit`. Used by tests that
/// exercise section/line building without an `App` to resolve expand state.
#[cfg(test)]
pub(crate) struct AllFit;

#[cfg(test)]
impl ImageExpandLevels for AllFit {
    fn expand_level(&self, _id: u64) -> ImageExpandLevel {
        ImageExpandLevel::Fit
    }
}

/// Adapter so prepare code can resolve per-image expand levels straight from the
/// app state without copying the whole map into this module.
pub(crate) struct AppExpandLevels<'a>(pub &'a dyn crate::tui::TuiState);

impl ImageExpandLevels for AppExpandLevels<'_> {
    fn expand_level(&self, id: u64) -> ImageExpandLevel {
        self.0.image_expand_level(id)
    }
}

/// Compute how many `(rows, cols)` an inline image occupies at `chat_width`,
/// capped at `cap_rows`. `cols` includes the 2-cell left border, matching what
/// the draw step actually paints, so layout (e.g. info widget placement) can
/// know the real horizontal extent.
fn fit_geometry_with_cap(width: u32, height: u32, chat_width: u16, cap_rows: u16) -> (u16, u16) {
    // Single source of truth for inline-fit placeholder geometry, shared with
    // the mermaid crate so diagrams and raster images stay in lockstep with
    // the draw-time fit math.
    mermaid::inline_fit_geometry(width, height, chat_width, cap_rows)
}

/// Compute `(rows, cols)` for an inline image at `chat_width`, given a viewport
/// height to cap against.
pub(super) fn fit_geometry(
    width: u32,
    height: u32,
    chat_width: u16,
    viewport_height: u16,
) -> (u16, u16) {
    let cap_rows = ((viewport_height as u32 * MAX_VIEWPORT_FRACTION_PERCENT as u32) / 100)
        .clamp(MIN_IMAGE_ROWS as u32, u16::MAX as u32) as u16;
    fit_geometry_with_cap(width, height, chat_width, cap_rows)
}

/// Compute `(rows, cols)` for an image anchored inside the transcript body at a
/// given expand level. Uses a fixed (viewport-independent) row cap so the body's
/// prepared lines stay valid across resizes (the body cache is keyed by width
/// only); the expand level only swaps which fixed cap applies.
pub(crate) fn fit_geometry_anchored(
    width: u32,
    height: u32,
    chat_width: u16,
    level: ImageExpandLevel,
) -> (u16, u16) {
    match level {
        ImageExpandLevel::Fit => {
            fit_geometry_with_cap(width, height, chat_width, level.anchored_cap_rows())
        }
        ImageExpandLevel::Large | ImageExpandLevel::Full => mermaid::inline_fit_geometry_upscaled(
            width,
            height,
            chat_width,
            level.anchored_cap_rows(),
        ),
    }
}

pub(super) fn register_level_geometries(item: &InlineImageItem, width: u16, fit: (u16, u16)) {
    mermaid::register_inline_level_geometries(
        item.id,
        [
            fit,
            mermaid::inline_fit_geometry_upscaled(
                item.width,
                item.height,
                width,
                ImageExpandLevel::Large.anchored_cap_rows(),
            ),
            mermaid::inline_fit_geometry_upscaled(
                item.width,
                item.height,
                width,
                ImageExpandLevel::Full.anchored_cap_rows(),
            ),
        ],
    );
}

/// Compute how many rows an inline image should occupy at `chat_width`, given a
/// viewport height to cap against.
#[cfg(test)]
pub(super) fn fit_rows(width: u32, height: u32, chat_width: u16, viewport_height: u16) -> u16 {
    fit_geometry(width, height, chat_width, viewport_height).0
}
