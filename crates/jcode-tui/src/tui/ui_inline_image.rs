// Purpose: Declare the inline image modules and expose the functions the transcript renderer and app call.
// Invariants: Only explicit re-exports leave this module, so callers keep the paths they had before the split.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchor_buckets.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm_failures.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/sections.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests.rs
// └── external: std [runtime]
//! Inline image transcript section.
//!
//! Images attached to the conversation (pasted screenshots, `read` of an image
//! file, generated images) render directly in the chat flow, sized to fit the
//! chat width with a capped height. This replaces the old "pinned image side
//! panel" surface.
//!
//! Design goals:
//! * **Lazy.** Prepare only needs each image's `(id, width, height)`, obtained
//!   from a cheap header parse (no full decode, no disk write, no retained
//!   bytes). The full decode + terminal transmit happens at draw time, and only
//!   for images currently on screen.
//! * **Single source of pixels.** The base64 payloads stay in their existing
//!   owner (`App::side_pane_images()`); this section keeps only ids and a small
//!   ingest-time payload registry so the draw step can materialize on demand.
//! * **Correct fit.** Images scale to fit width (preserving aspect) and cap at a
//!   fraction of the viewport so a tall screenshot never buries the transcript.

#[path = "ui_inline_image/anchor_buckets.rs"]
mod anchor_buckets;
#[path = "ui_inline_image/anchored_items.rs"]
mod anchored_items;
#[path = "ui_inline_image/geometry.rs"]
mod geometry;
#[path = "ui_inline_image/payloads.rs"]
mod payloads;
#[path = "ui_inline_image/prewarm.rs"]
mod prewarm;
#[path = "ui_inline_image/prewarm_failures.rs"]
mod prewarm_failures;
#[path = "ui_inline_image/sections.rs"]
mod sections;

pub(crate) use anchor_buckets::AnchoredInlineImages;
pub(crate) use anchored_items::resolve_anchored_items_cached;
pub(crate) use geometry::AppExpandLevels;
pub use geometry::ImageExpandLevel;
#[cfg(test)]
pub(crate) use geometry::{AllFit, InlineImageItem};
pub(super) use payloads::clear_staged_payloads;
#[cfg(test)]
pub(crate) use payloads::{materialize_visible, register_payload};
pub(crate) use payloads::{payload_for_copy, restage_requested_payloads};
pub(crate) use prewarm::{ensure_drawable, prefetch};
pub(crate) use sections::{anchored_image_lines, build_section};

#[cfg(test)]
use crate::tui::mermaid;
#[cfg(test)]
use anchor_buckets::ANCHORED_CACHE;
#[cfg(test)]
use anchored_items::{resolve_anchored_items, resolve_anchored_items_inner};
#[cfg(test)]
use geometry::{
    ANCHORED_MAX_ROWS, ImageExpandLevels, MAX_VIEWPORT_FRACTION_PERCENT, MIN_IMAGE_ROWS,
    fit_geometry, fit_geometry_anchored, fit_rows,
};
#[cfg(test)]
use jcode_tui_messages::ImageRegionRender;
#[cfg(test)]
use payloads::{
    PAYLOAD_REGISTRY, PAYLOAD_REGISTRY_MAX_BYTES, PAYLOAD_RESTAGE_ALL, PayloadRegistry,
};
#[cfg(test)]
use prewarm_failures::{
    PREWARM_FAILURE_MAX_ATTEMPTS, PREWARM_FIT_FAILURES, PREWARM_MATERIALIZE_FAILURES,
    PrewarmRequest, prewarm_failures_exhausted, record_fit_failure, record_materialize_failure,
};
#[cfg(test)]
use sections::image_label_line;
#[cfg(test)]
use std::sync::atomic::Ordering;

#[cfg(test)]
#[path = "ui_inline_image_tests.rs"]
mod tests;
