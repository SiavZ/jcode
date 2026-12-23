// Purpose: Draw centered or top-clipped terminal images and reuse compatible protocol state.
// Invariants: Respect buffer clipping, export markers and the requested crop direction on redraw.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── external: image [runtime]
// ├── external: ratatui [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// └── crates/jcode-tui/src/tui/ui_viewport/images.rs
use super::*;

/// Render an image at the given area using ratatui-image
/// If centered is true, the image will be horizontally centered within the area
/// If crop_top is true, clip from the top to show the bottom portion when partially visible
/// Returns the number of rows used
///
/// ## Optimizations
/// - Uses blocking locks for consistent rendering (no frame skipping)
/// - Skips render if area and settings unchanged from last frame
/// - Uses Fit mode for small terminals to scale instead of crop
/// - Only clears area if render fails
/// - Draws a left border (like code blocks) for visual consistency
pub fn render_image_widget(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    centered: bool,
    crop_top: bool,
) -> u16 {
    // In video export mode, skip terminal image protocol rendering.
    // The placeholder marker stays in the buffer so the SVG pipeline
    // can detect it and embed the cached PNG directly.
    if VIDEO_EXPORT_MODE.load(Ordering::Relaxed) {
        return area.height;
    }

    let buf_area = *buf.area();
    let area = area.intersection(buf_area);

    if area.width == 0 || area.height == 0 {
        return 0;
    }

    // Skip if area is too small (need room for border + image)
    if area.width <= BORDER_WIDTH {
        return 0;
    }

    // Draw left border (vertical bar like code blocks)
    draw_left_border(buf, area);

    // Adjust area for image (after border)
    let image_area = Rect {
        x: area.x + BORDER_WIDTH,
        y: area.y,
        width: area.width - BORDER_WIDTH,
        height: area.height,
    };

    // Skip if image area is too small
    if image_area.width == 0 {
        return area.height;
    }

    let min_cached_width = PICKER
        .get()
        .and_then(|p| p.as_ref())
        .map(|picker| image_area.width as u32 * picker.font_size().0 as u32);
    let cached = get_cached_diagram_prefer_width(hash, min_cached_width);
    let (img_width, path) = if let Some(cached) = cached {
        (cached.width, Some(cached.path))
    } else {
        (0, None)
    };

    // Calculate the actual render area (potentially centered within image_area)
    let render_area = if centered && img_width > 0 {
        // Calculate actual rendered width in terminal cells
        let rendered_width = if let Some(Some(picker)) = PICKER.get() {
            let font_size = picker.font_size();
            let img_width_cells = (img_width as f32 / font_size.0 as f32).ceil() as u16;
            img_width_cells.min(image_area.width)
        } else {
            image_area.width
        };

        // Center horizontally within image_area
        let x_offset = (image_area.width.saturating_sub(rendered_width)) / 2;
        Rect {
            x: image_area.x + x_offset,
            y: image_area.y,
            width: rendered_width,
            height: image_area.height,
        }
    } else {
        image_area
    };

    if protocol::use_classic_kitty()
        && PICKER
            .get()
            .and_then(|picker| picker.as_ref())
            .is_some_and(|picker| picker.protocol_type() == ProtocolType::Kitty)
    {
        return if path.as_ref().is_some_and(|path| {
            kitty_classic::render_widget(
                hash,
                path,
                render_area,
                buf,
                Resize::Crop(Some(CropOptions {
                    clip_top: crop_top,
                    clip_left: false,
                })),
            )
        }) {
            area.height
        } else {
            0
        };
    }

    // Try to render from existing state - single lock for the whole operation
    {
        let mut state = IMAGE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let needs_reset = state
            .get(&hash)
            .map(|s| {
                s.resize_mode != ResizeMode::Crop
                    || path
                        .as_ref()
                        .map(|p| s.source_path.as_path() != p.as_path())
                        .unwrap_or(false)
            })
            .unwrap_or(false);
        if needs_reset {
            state.remove(&hash);
        }
        if let Some(img_state) = state.get_mut(hash) {
            img_state.resize_mode = ResizeMode::Crop;
            img_state.last_viewport = None;
            // Always use Crop mode - no rescaling during scroll
            let crop_opts = CropOptions {
                clip_top: crop_top,
                clip_left: false,
            };

            // If crop direction changed, force a re-encode so we don't reuse stale data
            if img_state.last_crop_top != crop_top {
                img_state
                    .protocol
                    .resize_encode(&Resize::Crop(Some(crop_opts)), render_area);
                img_state.last_crop_top = crop_top;
            }

            // Track whether this is a geometry-identical frame (for skipped_renders stat).
            let same_area = img_state.last_area == Some(render_area);
            let state_key = LastRenderState {
                area: render_area,
                crop_top,
                resize_mode: ResizeMode::Crop,
            };
            {
                let last_same = LAST_RENDER
                    .lock()
                    .ok()
                    .and_then(|mut map| {
                        let prev = map.get(&hash).cloned();
                        super::bounded_bookkeeping_insert(&mut map, hash, state_key.clone());
                        prev
                    })
                    .map(|prev| prev == state_key)
                    .unwrap_or(false);
                if last_same
                    && same_area
                    && let Ok(mut dbg) = MERMAID_DEBUG.lock()
                {
                    dbg.stats.skipped_renders += 1;
                }
            }
            if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
                dbg.stats.image_state_hits += 1;
            }
            if !render_stateful_image_safe(
                hash,
                render_area,
                buf,
                &mut img_state.protocol,
                Resize::Crop(Some(crop_opts)),
            ) {
                return 0;
            }
            img_state.last_area = Some(render_area);
            return area.height;
        }
    }

    // State miss - need to load image from cache
    if let Some(path) = path
        && let Some(Some(picker)) = PICKER.get()
        && let Ok(img) = image::open(&path)
    {
        if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
            dbg.stats.image_state_misses += 1;
        }
        let source_bytes = img.as_bytes().len();
        let protocol = protocol::new_resize_protocol(picker, img);

        let mut state = IMAGE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.insert(
            hash,
            ImageState {
                protocol,
                source_path: path.clone(),
                source_bytes,
                last_area: Some(render_area),
                resize_mode: ResizeMode::Crop,
                last_crop_top: false,
                last_viewport: None,
            },
        );

        if let Some(img_state) = state.get_mut(hash) {
            let crop_opts = CropOptions {
                clip_top: crop_top,
                clip_left: false,
            };
            img_state.last_crop_top = crop_top;
            if !render_stateful_image_safe(
                hash,
                render_area,
                buf,
                &mut img_state.protocol,
                Resize::Crop(Some(crop_opts)),
            ) {
                return 0;
            }
            return area.height;
        }
    }

    // Render failed - clear the area to avoid showing stale content
    let clr_area = area.intersection(buf_area);
    if clr_area.width > 0 && clr_area.height > 0 {
        jcode_tui_workspace::color_support::clear_buf(clr_area, buf);
    }

    0
}
