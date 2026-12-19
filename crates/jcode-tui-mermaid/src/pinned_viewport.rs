// Purpose: Render zoomed and panned source regions using Kitty or a cropped resize protocol.
// Invariants: Clamp source windows and scale complete zoomed crops to fill the destination cells.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── external: ratatui [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_01.rs
// └── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
use super::*;

pub(super) fn viewport_crop_should_scale_to_area(
    crop_w: u32,
    crop_h: u32,
    view_w_px: u32,
    view_h_px: u32,
) -> bool {
    crop_w == view_w_px && crop_h == view_h_px
}

/// Render an image by cropping a viewport (for pan/scroll in pinned pane).
pub fn render_image_widget_viewport(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u8,
    draw_border: bool,
) -> u16 {
    render_image_widget_viewport_precise(
        hash,
        area,
        buf,
        scroll_x,
        scroll_y,
        zoom_percent as u16,
        draw_border,
    )
}

/// Render a cropped viewport of an image using a wider zoom range than the
/// interactive user zoom. This is used by automatic fit-fill layouts where a
/// very wide or very short diagram needs more than 200% zoom before the crop
/// has the same aspect ratio as the pane. The manual public viewport keeps the
/// historical u8/200% behavior; this path is intentionally opt-in.
pub fn render_image_widget_viewport_precise(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u16,
    draw_border: bool,
) -> u16 {
    if VIDEO_EXPORT_MODE.load(Ordering::Relaxed) {
        return area.height;
    }

    let buf_area = *buf.area();
    let area = area.intersection(buf_area);

    if area.width == 0 || area.height == 0 {
        return 0;
    }

    let border_width = if draw_border { BORDER_WIDTH } else { 0 };
    if area.width <= border_width {
        return 0;
    }

    if draw_border {
        draw_left_border(buf, area);
    }

    let image_area = Rect {
        x: area.x + border_width,
        y: area.y,
        width: area.width - border_width,
        height: area.height,
    };

    if image_area.width == 0 || image_area.height == 0 {
        return 0;
    }

    let picker = match PICKER.get().and_then(|p| p.as_ref()) {
        Some(picker) => picker,
        None => return 0,
    };

    let cached = match get_cached_diagram_in_memory(hash).or_else(|| get_cached_diagram(hash, None))
    {
        Some(cached) => cached,
        None => return 0,
    };
    let source_path = cached.path.clone();

    let source = match load_source_image(hash, &source_path) {
        Some(img) => img,
        None => return 0,
    };

    let font_size = picker.font_size();
    let zoom = zoom_percent.clamp(50, 1000) as u32;
    let view_w_px = (image_area.width as u32)
        .saturating_mul(font_size.0 as u32)
        .saturating_mul(100)
        / zoom;
    let view_h_px = (image_area.height as u32)
        .saturating_mul(font_size.1 as u32)
        .saturating_mul(100)
        / zoom;
    if view_w_px == 0 || view_h_px == 0 {
        return 0;
    }

    let img_width = source.width();
    let img_height = source.height();
    let max_scroll_x = img_width.saturating_sub(view_w_px);
    let max_scroll_y = img_height.saturating_sub(view_h_px);

    let cell_w_px = ((font_size.0 as u32).saturating_mul(100) / zoom).max(1);
    let cell_h_px = ((font_size.1 as u32).saturating_mul(100) / zoom).max(1);
    let scroll_x_px = (scroll_x.max(0) as u32)
        .saturating_mul(cell_w_px)
        .min(max_scroll_x);
    let scroll_y_px = (scroll_y.max(0) as u32)
        .saturating_mul(cell_h_px)
        .min(max_scroll_y);

    let crop_w = view_w_px.min(img_width.saturating_sub(scroll_x_px));
    let crop_h = view_h_px.min(img_height.saturating_sub(scroll_y_px));
    if crop_w == 0 || crop_h == 0 {
        return 0;
    }
    let viewport_resize = || {
        if viewport_crop_should_scale_to_area(crop_w, crop_h, view_w_px, view_h_px) {
            // A viewport crop is intentionally smaller than the destination
            // cell area when zoomed in. Scale it back up to the destination,
            // otherwise Resize::Fit leaves the crop at source pixel size and
            // the pane visually stays tiny despite a fit-fill plan.
            Resize::Scale(None)
        } else {
            // If the requested viewport is larger than the source image on an
            // axis, preserve aspect ratio instead of stretching the full image.
            Resize::Fit(None)
        }
    };

    let viewport = ViewportState {
        scroll_x_px,
        scroll_y_px,
        view_w_px,
        view_h_px,
    };

    if picker.protocol_type() == ProtocolType::Kitty && protocol::use_classic_kitty() {
        let state_hash = kitty_state::state_hash(hash, None, font_size);
        if ensure_kitty_viewport_state(state_hash, &source_path, source.as_ref(), 100, font_size)
            .is_none()
        {
            return 0;
        }
        let width = div_ceil_u32_local(crop_w.saturating_mul(zoom) / 100, font_size.0.max(1) as u32)
            .min(image_area.width as u32) as u16;
        let height =
            div_ceil_u32_local(crop_h.saturating_mul(zoom) / 100, font_size.1.max(1) as u32)
                .min(image_area.height as u32) as u16;
        let destination = Rect {
            width,
            height,
            ..image_area
        };
        return if kitty_classic::render_crop(
            state_hash,
            destination,
            buf,
            (scroll_x_px, scroll_y_px, crop_w, crop_h),
        ) {
            area.height
        } else {
            0
        };
    }

    if zoom_percent <= 200
        && picker.protocol_type() == ProtocolType::Kitty
        && let Some((_, full_cols, full_rows)) = ensure_kitty_viewport_state(
            hash,
            &source_path,
            source.as_ref(),
            zoom_percent as u8,
            font_size,
        )
    {
        let scroll_x_cells = (scroll_x.max(0) as u16).min(full_cols.saturating_sub(1));
        let scroll_y_cells = (scroll_y.max(0) as u16).min(full_rows.saturating_sub(1));
        if can_use_kitty_virtual_viewport(full_cols, full_rows, scroll_x_cells, scroll_y_cells) {
            let visible_width = image_area
                .width
                .min(full_cols.saturating_sub(scroll_x_cells));
            let visible_height = image_area
                .height
                .min(full_rows.saturating_sub(scroll_y_cells));
            if let Ok(mut state) = IMAGE_STATE.lock()
                && let Some(img_state) = state.get_mut(hash)
            {
                img_state.last_area = Some(image_area);
                img_state.last_viewport = Some(viewport);
            }
            if render_kitty_virtual_viewport(
                hash,
                image_area,
                buf,
                scroll_x_cells,
                scroll_y_cells,
                visible_width,
                visible_height,
            ) {
                return area.height;
            }
        }
    }

    {
        let mut state = IMAGE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let needs_reset = state
            .get(&hash)
            .map(|s| {
                s.resize_mode != ResizeMode::Viewport
                    || s.source_path.as_path() != source_path.as_path()
            })
            .unwrap_or(false);
        if needs_reset {
            state.remove(&hash);
        }
        if let Some(img_state) = state.get_mut(hash)
            && img_state.last_viewport == Some(viewport)
        {
            if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
                dbg.stats.viewport_state_reuse_hits += 1;
            }
            if !render_stateful_image_safe(
                hash,
                image_area,
                buf,
                &mut img_state.protocol,
                viewport_resize(),
            ) {
                return 0;
            }
            img_state.last_area = Some(image_area);
            return area.height;
        }
    }

    let cropped = source.crop_imm(scroll_x_px, scroll_y_px, crop_w, crop_h);
    if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
        dbg.stats.viewport_protocol_rebuilds += 1;
    }
    let source_bytes = cropped.as_bytes().len();
    let protocol = protocol::new_resize_protocol(picker, cropped);

    let mut state = IMAGE_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.insert(
        hash,
        ImageState {
            protocol,
            source_path,
            source_bytes,
            last_area: Some(image_area),
            resize_mode: ResizeMode::Viewport,
            last_crop_top: false,
            last_viewport: Some(viewport),
        },
    );

    if let Some(img_state) = state.get_mut(hash) {
        if !render_stateful_image_safe(
            hash,
            image_area,
            buf,
            &mut img_state.protocol,
            viewport_resize(),
        ) {
            return 0;
        }
        return area.height;
    }

    0
}

#[cfg(test)]
#[path = "kitty_viewport_leak_tests.rs"]
mod kitty_viewport_leak_tests;
