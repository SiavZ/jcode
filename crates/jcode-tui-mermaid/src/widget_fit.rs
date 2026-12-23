// Purpose: Render images with fit or scale resize modes and optional centering and borders.
// Invariants: Reuse only compatible protocol state and preserve the choice to allow or prevent enlargement.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/widget_fit.rs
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
// crates/jcode-tui-mermaid/src/widget_fit.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// └── crates/jcode-tui/src/tui/ui_viewport/images.rs
use super::*;

/// Render an image using Fit mode (scales to fit the available area).
/// draw_border controls whether a left border is drawn like code blocks.
pub fn render_image_widget_fit(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    centered: bool,
    draw_border: bool,
) -> u16 {
    render_image_widget_fit_inner(hash, area, buf, centered, draw_border, false)
}

pub fn render_image_widget_scale(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    draw_border: bool,
) -> u16 {
    render_image_widget_fit_inner(hash, area, buf, false, draw_border, true)
}

fn render_image_widget_fit_inner(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    centered: bool,
    draw_border: bool,
    scale_up: bool,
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

    if image_area.width == 0 {
        return area.height;
    }

    let min_cached_width = if scale_up {
        None
    } else {
        PICKER
            .get()
            .and_then(|p| p.as_ref())
            .map(|picker| image_area.width as u32 * picker.font_size().0 as u32)
    };
    let cached = get_cached_diagram_prefer_width(hash, min_cached_width);
    let (img_width, path) = if let Some(cached) = cached {
        (cached.width, Some(cached.path))
    } else {
        (0, None)
    };

    let render_area = if centered && img_width > 0 {
        let rendered_width = if let Some(Some(picker)) = PICKER.get() {
            let font_size = picker.font_size();
            let img_width_cells = (img_width as f32 / font_size.0 as f32).ceil() as u16;
            img_width_cells.min(image_area.width)
        } else {
            image_area.width
        };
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
        let resize = if scale_up {
            Resize::Scale(None)
        } else {
            Resize::Fit(None)
        };
        return if path
            .as_ref()
            .is_some_and(|path| kitty_classic::render_widget(hash, path, render_area, buf, resize))
        {
            area.height
        } else {
            0
        };
    }

    {
        let mut state = IMAGE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let target_mode = if scale_up {
            ResizeMode::Scale
        } else {
            ResizeMode::Fit
        };
        let resize = if scale_up {
            Resize::Scale(None)
        } else {
            Resize::Fit(None)
        };
        let needs_reset = state
            .get(&hash)
            .map(|s| {
                s.resize_mode != target_mode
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
            img_state.resize_mode = target_mode;
            img_state.last_viewport = None;
            // Track identical-geometry frames for skipped_renders stat.
            let same_area = img_state.last_area == Some(render_area);
            let state_key = LastRenderState {
                area: render_area,
                crop_top: false,
                resize_mode: target_mode,
            };
            {
                let last_same = LAST_RENDER.lock().is_ok_and(|mut map| {
                    let same = map.get(&hash) == Some(&state_key);
                    super::bounded_bookkeeping_insert(&mut map, hash, state_key);
                    same
                });
                if last_same
                    && same_area
                    && let Ok(mut dbg) = MERMAID_DEBUG.lock()
                {
                    dbg.stats.skipped_renders += 1;
                }
            }
            if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
                dbg.stats.image_state_hits += 1;
                dbg.stats.fit_state_reuse_hits += 1;
            }
            if !render_stateful_image_safe(hash, render_area, buf, &mut img_state.protocol, resize)
            {
                return 0;
            }
            img_state.last_area = Some(render_area);
            return area.height;
        }
    }

    if let Some(path) = path
        && let Some(Some(picker)) = PICKER.get()
        && let Ok(img) = image::open(&path)
    {
        if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
            dbg.stats.image_state_misses += 1;
            dbg.stats.fit_protocol_rebuilds += 1;
        }
        let target_mode = if scale_up {
            ResizeMode::Scale
        } else {
            ResizeMode::Fit
        };
        let resize = if scale_up {
            Resize::Scale(None)
        } else {
            Resize::Fit(None)
        };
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
                resize_mode: target_mode,
                last_crop_top: false,
                last_viewport: None,
            },
        );

        if let Some(img_state) = state.get_mut(hash) {
            if !render_stateful_image_safe(hash, render_area, buf, &mut img_state.protocol, resize)
            {
                return 0;
            }
            return area.height;
        }
    }

    let clr_area = area.intersection(buf_area);
    if clr_area.width > 0 && clr_area.height > 0 {
        jcode_tui_workspace::color_support::clear_buf(clr_area, buf);
    }

    0
}
