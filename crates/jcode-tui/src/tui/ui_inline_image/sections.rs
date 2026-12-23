// Purpose: Build the label, note and placeholder rows for inline images.
// Invariants: Labels are cut to one terminal row, and hidden images keep only their label row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image/sections.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::geometry::{
    ImageExpandLevel, ImageExpandLevels, InlineImageItem, fit_geometry, fit_geometry_anchored,
    register_level_geometries,
};
use crate::tui::mermaid;
use jcode_tui_messages::{ImageRegion, ImageRegionRender, PreparedMessages};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

/// Build the dim label line shown above an inline image, e.g.
/// `  screenshot.png  1920×1080`, with a trailing show/hide badge
/// (`[Alt⇧I] hide` / `[Alt⇧I] show image`) so the toggle is
/// discoverable right where the image renders. The line is kept deliberately
/// short so it fits on one row; there is no visible expand badge, but clicking
/// the rendered image body still cycles the per-image size
/// (see `inline_image_body_target_from_screen`).
pub(crate) fn image_label_line(
    item: &InlineImageItem,
    width: u16,
    images_visible: bool,
    _level: ImageExpandLevel,
) -> Line<'static> {
    let dims = format!("{}×{}", item.width, item.height);
    let label = if item.label.is_empty() {
        dims
    } else {
        format!("{}  {}", item.label, dims)
    };
    let dim = Style::default().add_modifier(Modifier::DIM);
    let prefix = Line::from(vec![Span::styled("  ", dim), Span::styled(label, dim)]);
    if item.collapsed_by_default && !images_visible {
        return jcode_tui_render::truncate_line_preserving_suffix_to_width(
            &prefix,
            &Line::from(Span::styled(" · click to show image", dim)),
            width as usize,
        );
    }
    let mut suffix = vec![Span::raw("  ")];
    suffix.extend(super::super::viewport::shortcut_badge_spans(
        'I', dim, dim, dim,
    ));
    suffix.push(Span::raw(" "));
    if images_visible {
        suffix.push(Span::styled("hide", dim));
    } else {
        suffix.push(Span::styled(
            "show image",
            Style::default().add_modifier(Modifier::DIM | Modifier::ITALIC),
        ));
    }
    jcode_tui_render::truncate_line_preserving_suffix_to_width(
        &prefix,
        &Line::from(suffix),
        width as usize,
    )
}

fn image_fallback_note_line(width: u16) -> Line<'static> {
    jcode_tui_render::truncate_line_with_ellipsis_to_width(
        &mermaid::text_image_fallback_note_line(),
        width as usize,
    )
}

fn collapsed_image_marker(id: u64) -> Line<'static> {
    mermaid::inline_image_placeholder_lines(id, 0, 0).remove(0)
}

/// Lines for images anchored at a transcript message: per image, a leading
/// blank, a dim label, a geometry-encoding marker line plus blank placeholder
/// rows (recognized by the image-region scan), and a trailing blank. When
/// `images_visible` is false the image collapses to just its label stub (with
/// a `show image` badge) and no placeholder rows are emitted, so nothing is
/// painted.
pub(crate) fn anchored_image_lines(
    items: &[InlineImageItem],
    width: u16,
    images_visible: bool,
    levels: &dyn ImageExpandLevels,
) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for item in items {
        let level = levels.expand_level(item.id);
        let images_visible =
            images_visible && (!item.collapsed_by_default || level != ImageExpandLevel::Fit);
        let fit = fit_geometry_anchored(item.width, item.height, width, ImageExpandLevel::Fit);
        register_level_geometries(item, width, fit);
        lines.push(Line::from(""));
        lines.push(image_label_line(item, width, images_visible, level));
        if images_visible {
            let (rows, cols) = fit_geometry_anchored(item.width, item.height, width, level);
            lines.extend(mermaid::inline_image_placeholder_lines(item.id, rows, cols));
            if item.uses_text_fallback {
                lines.push(image_fallback_note_line(width));
            }
        } else if item.collapsed_by_default {
            // A zero-height region keeps the label clickable without decoding
            // or drawing pixels. Reuse the trailing spacer for its marker.
            lines.push(collapsed_image_marker(item.id));
            continue;
        }
        lines.push(Line::from(""));
    }
    lines
}

/// Build the inline-images prepared section: a heading + correctly-sized
/// placeholder per image, with explicit `image_regions` (render = Fit) that the
/// viewport draws lazily. When `images_visible` is false each image collapses
/// to its label stub and no regions are emitted.
pub(crate) fn build_section(
    items: &[InlineImageItem],
    width: u16,
    viewport_height: u16,
    prefix_blank: bool,
    images_visible: bool,
    levels: &dyn ImageExpandLevels,
) -> PreparedMessages {
    use std::sync::Arc;

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut image_regions: Vec<ImageRegion> = Vec::new();

    if items.is_empty() {
        return empty();
    }

    if prefix_blank {
        lines.push(Line::from(""));
    }

    for item in items {
        let level = levels.expand_level(item.id);
        let images_visible =
            images_visible && (!item.collapsed_by_default || level != ImageExpandLevel::Fit);
        let fit = fit_geometry(item.width, item.height, width, viewport_height);
        register_level_geometries(item, width, fit);
        lines.push(image_label_line(item, width, images_visible, level));

        if !images_visible && item.collapsed_by_default {
            image_regions.push(ImageRegion {
                abs_line_idx: lines.len(),
                end_line: lines.len(),
                hash: item.id,
                height: 0,
                width: 0,
                render: ImageRegionRender::Fit,
            });
        }

        if images_visible {
            // The bottom (unanchored) section is rebuilt every frame, not body
            // cached, so a viewport-relative default fit is fine here. Expanded
            // levels use the discrete fixed caps so they grow predictably.
            let (rows, cols) = match level {
                ImageExpandLevel::Fit => fit,
                _ => mermaid::inline_fit_geometry_upscaled(
                    item.width,
                    item.height,
                    width,
                    level.anchored_cap_rows(),
                ),
            };
            let region_start = lines.len();
            for _ in 0..rows {
                lines.push(Line::from(""));
            }
            image_regions.push(ImageRegion {
                abs_line_idx: region_start,
                end_line: region_start + rows as usize,
                hash: item.id,
                height: rows,
                width: cols,
                render: ImageRegionRender::Fit,
            });
            if item.uses_text_fallback {
                lines.push(image_fallback_note_line(width));
            }
        }
        // Trailing spacer between images.
        lines.push(Line::from(""));
    }

    let line_count = lines.len();
    let plain: Vec<String> = lines
        .iter()
        .map(jcode_tui_render::line_plain_text)
        .collect();

    PreparedMessages {
        wrapped_lines: lines,
        wrapped_plain_lines: Arc::new(plain),
        wrapped_copy_offsets: Arc::new(vec![0; line_count]),
        raw_plain_lines: Arc::new(Vec::new()),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions,
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    }
}

fn empty() -> PreparedMessages {
    use std::sync::Arc;
    PreparedMessages {
        wrapped_lines: Vec::new(),
        wrapped_plain_lines: Arc::new(Vec::new()),
        wrapped_copy_offsets: Arc::new(Vec::new()),
        raw_plain_lines: Arc::new(Vec::new()),
        wrapped_line_map: Arc::new(Vec::new()),
        wrapped_user_indices: Vec::new(),
        wrapped_user_prompt_starts: Vec::new(),
        wrapped_user_prompt_ends: Vec::new(),
        user_prompt_texts: Vec::new(),
        image_regions: Vec::new(),
        edit_tool_ranges: Vec::new(),
        copy_targets: Vec::new(),
        message_boundaries: Vec::new(),
        mermaid_pending_epoch: None,
    }
}
