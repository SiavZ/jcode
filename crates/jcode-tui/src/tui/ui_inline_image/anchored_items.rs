// Purpose: Resolve transcript images into anchored buckets with ids and dimensions.
// Invariants: Only image headers are decoded, and hidden images do not stage payload bytes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchor_buckets.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// └── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
use super::anchor_buckets::{ANCHORED_CACHE, AnchoredInlineImages};
use super::geometry::InlineImageItem;
use super::payloads::{clear_staged_payloads, register_payload};
use crate::tui::mermaid;

fn resolve_item(
    image: &crate::session::RenderedImage,
    stage_payload: bool,
) -> Option<InlineImageItem> {
    let (id, width, height) = mermaid::inline_image_dims(&image.media_type, &image.data)?;
    if stage_payload {
        register_payload(id, &image.media_type, &image.data);
    }
    let label = image
        .label
        .clone()
        .unwrap_or_else(|| image.media_type.clone());
    Some(InlineImageItem {
        id,
        width,
        height,
        label,
        uses_text_fallback: mermaid::uses_text_image_fallback(),
        // Images render inline by default, including tool-produced ones
        // (generated images, screenshots). Users can still hide all inline
        // images with the global toggle.
        collapsed_by_default: false,
    })
}

/// Resolve rendered images into anchored buckets (tool call / user prompt /
/// unanchored). Same lazy header-only cost profile as [`resolve_item`].
#[cfg(test)]
pub(crate) fn resolve_anchored_items(
    images: &[crate::session::RenderedImage],
) -> AnchoredInlineImages {
    resolve_anchored_items_inner(images, true)
}

pub(super) fn resolve_anchored_items_inner(
    images: &[crate::session::RenderedImage],
    stage_payloads: bool,
) -> AnchoredInlineImages {
    let mut result = AnchoredInlineImages::default();
    for image in images {
        let Some(item) = resolve_item(image, stage_payloads) else {
            continue;
        };
        match &image.anchor {
            Some(crate::session::RenderedImageAnchor::ToolCall { id }) => {
                result.by_tool.entry(id.clone()).or_default().push(item);
            }
            Some(crate::session::RenderedImageAnchor::UserPrompt { ordinal }) => {
                result.by_prompt.entry(*ordinal).or_default().push(item);
            }
            None => result.unanchored.push(item),
        }
    }
    result
}

/// Resolve the app's images into anchored buckets, cached by the image-set
/// signature. Returns an empty result without touching payloads when the app
/// has no images or inline images are hidden.
pub(crate) fn resolve_anchored_items_cached(
    app: &dyn crate::tui::TuiState,
) -> std::sync::Arc<AnchoredInlineImages> {
    if !app.pin_images() {
        clear_staged_payloads();
        return std::sync::Arc::new(AnchoredInlineImages::default());
    }
    let signature = app.side_pane_images_signature();
    if signature.0 == 0 {
        clear_staged_payloads();
        return std::sync::Arc::new(AnchoredInlineImages::default());
    }
    let stage_payloads = app.inline_images_visible();
    if !stage_payloads {
        clear_staged_payloads();
    }
    let key = (signature, stage_payloads);
    if let Ok(cache) = ANCHORED_CACHE.lock()
        && let Some((cached_sig, cached)) = cache.as_ref()
        && *cached_sig == key
    {
        return cached.clone();
    }
    let resolved = std::sync::Arc::new(resolve_anchored_items_inner(
        &app.side_pane_images(),
        stage_payloads,
    ));
    if let Ok(mut cache) = ANCHORED_CACHE.lock() {
        *cache = Some((key, resolved.clone()));
    }
    resolved
}
