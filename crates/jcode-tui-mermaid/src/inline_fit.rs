// Purpose: Probe or prewarm fitted image state and draw the visible slice of a fixed placeholder.
// Invariants: Crop from already fitted pixels during scrolling and use the actual image extent for borders.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── external: ratatui [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// └── crates/jcode-tui/src/tui/ui_viewport/images.rs
use super::*;

/// Cheap cache probe for the inline fit state: returns the placement triple
/// when the transmitted pixels already match `(target_cols, target_rows)` at
/// this font size, without touching the source image at all. Keeps steady-state
/// frames free of source-cache locks and (worst case) re-decodes.
fn probe_kitty_fit_state(
    hash: u64,
    source_path: &Path,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> Option<(u32, u16, u16)> {
    let Ok(mut cache) = KITTY_VIEWPORT_STATE.lock() else {
        return None;
    };
    let state = cache.get_mut(hash)?;
    (state.source_path == source_path
        && state.font_size == font_size
        && state.fit_target == Some((target_cols, target_rows)))
    .then_some((state.unique_id, state.full_cols, state.full_rows))
}

/// Readiness of the stable-fit path for an inline image at a given placeholder
/// geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineFitReadiness {
    /// Protocol state (Kitty) or a pre-scaled decoded source (other protocols)
    /// already exists for this geometry.
    Ready,
    /// The scaled state is missing. Building it on the UI thread costs tens of
    /// milliseconds for a large screenshot, so callers should prewarm it
    /// off-thread via [`prewarm_inline_fit_state`].
    NeedsPrewarm,
    /// The stable-fit fast path does not apply (no picker or video export).
    Unsupported,
}

/// Check whether stable-fit state for `hash` is ready at the
/// `(target_cols, target_rows)` placeholder geometry. Cheap: bounded in-memory
/// cache probes only, with no decoding or filesystem access.
pub fn inline_fit_readiness(
    hash: u64,
    target_cols: u16,
    target_rows: u16,
    draw_border: bool,
) -> InlineFitReadiness {
    if VIDEO_EXPORT_MODE.load(Ordering::Relaxed) {
        return InlineFitReadiness::Unsupported;
    }
    let picker = match PICKER.get().and_then(|p| p.as_ref()) {
        Some(picker) => picker,
        None => return InlineFitReadiness::Unsupported,
    };
    // Hot path: runs on the UI thread for every visible and prefetched image,
    // every frame. Use the in-memory-only cache lookup so steady-state scrolling
    // never pays a `path.exists()` stat syscall per image per frame.
    let Some(cached) = get_cached_diagram_in_memory(hash) else {
        return InlineFitReadiness::NeedsPrewarm;
    };
    let border_width = if draw_border { BORDER_WIDTH } else { 0 };
    let fit_cols = target_cols.saturating_sub(border_width);
    let ready = if picker.protocol_type() == ProtocolType::Kitty {
        probe_kitty_fit_state(
            kitty_state::state_hash(hash, Some((fit_cols, target_rows)), picker.font_size()),
            &cached.path,
            fit_cols,
            target_rows,
            picker.font_size(),
        )
        .is_some()
    } else {
        fitted_source_is_ready(
            hash,
            &cached.path,
            fit_cols,
            target_rows,
            picker.font_size(),
        )
    };
    if ready {
        InlineFitReadiness::Ready
    } else {
        InlineFitReadiness::NeedsPrewarm
    }
}

/// Build the protocol-specific stable-fit state for an inline image, mirroring
/// the geometry math of [`render_image_widget_fit_stable`]. Intended to run off
/// the UI thread so the first visible frame of a large image does not hitch the
/// render loop. Kitty builds its transmit state; other protocols retain a
/// byte-bounded pre-scaled source for cheap visible-row crops.
/// Returns true when the state exists afterwards.
pub fn prewarm_inline_fit_state(
    hash: u64,
    target_cols: u16,
    target_rows: u16,
    draw_border: bool,
) -> bool {
    let picker = match PICKER.get().and_then(|p| p.as_ref()) {
        Some(picker) => picker,
        None => return false,
    };
    let Some(cached) = get_cached_diagram(hash, None) else {
        return false;
    };
    let font_size = picker.font_size();
    let border_width = if draw_border { BORDER_WIDTH } else { 0 };
    let fit_cols = target_cols.saturating_sub(border_width);
    if picker.protocol_type() != ProtocolType::Kitty {
        return load_fitted_source(hash, &cached.path, fit_cols, target_rows, font_size).is_some();
    }
    let state_hash = kitty_state::state_hash(hash, Some((fit_cols, target_rows)), font_size);
    if probe_kitty_fit_state(state_hash, &cached.path, fit_cols, target_rows, font_size).is_some() {
        return true;
    }
    let Some(source) = load_source_image(hash, &cached.path) else {
        return false;
    };
    let prepared = ensure_kitty_fit_state(
        state_hash,
        &cached.path,
        source.as_ref(),
        fit_cols,
        target_rows,
        font_size,
    )
    .is_some();
    drop(source);
    release_source_image(hash, &cached.path);
    prepared
}

/// Convert a row scroll over a fitted image into an exact source-pixel crop and
/// visible cell extent. Kept protocol-independent so the geometry can be tested
/// without a terminal.
pub(super) fn fitted_scroll_crop(
    image_width: u32,
    image_height: u32,
    font_size: (u16, u16),
    available_cols: u16,
    available_rows: u16,
    skip_rows: u16,
) -> Option<(u32, u32, u16, u16)> {
    if image_width == 0 || image_height == 0 || available_cols == 0 || available_rows == 0 {
        return None;
    }
    let font_w = font_size.0.max(1) as u32;
    let font_h = font_size.1.max(1) as u32;
    let full_cols = div_ceil_u32_local(image_width, font_w).min(u16::MAX as u32) as u16;
    let full_rows = div_ceil_u32_local(image_height, font_h).min(u16::MAX as u32) as u16;
    if skip_rows >= full_rows {
        return None;
    }
    let visible_cols = available_cols.min(full_cols);
    let visible_rows = available_rows.min(full_rows.saturating_sub(skip_rows));
    if visible_cols == 0 || visible_rows == 0 {
        return None;
    }
    let scroll_y_px = (skip_rows as u32).saturating_mul(font_h).min(image_height);
    let crop_h_px = (visible_rows as u32)
        .saturating_mul(font_h)
        .min(image_height.saturating_sub(scroll_y_px));
    (crop_h_px > 0).then_some((scroll_y_px, crop_h_px, visible_cols, visible_rows))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_non_kitty_fit_stable(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    target_cols: u16,
    target_rows: u16,
    skip_rows: u16,
    centered: bool,
    draw_border: bool,
    picker: &Picker,
    cached: CachedDiagram,
) -> bool {
    let border_width = if draw_border { BORDER_WIDTH } else { 0 };
    let fit_cols = target_cols.saturating_sub(border_width);
    let font_size = picker.font_size();
    let source_path = cached.path;
    let Some(source) = load_fitted_source(hash, &source_path, fit_cols, target_rows, font_size)
    else {
        return false;
    };
    let (full_cols, full_rows) = cell_rect_for_image(source.as_ref(), font_size);

    let mut available = Rect {
        x: area.x + border_width,
        y: area.y,
        width: area.width - border_width,
        height: area.height,
    };
    let Some((scroll_y_px, crop_h_px, visible_cols, visible_rows)) = fitted_scroll_crop(
        source.width(),
        source.height(),
        font_size,
        available.width,
        available.height,
        skip_rows,
    ) else {
        clear_image_area(area, buf);
        return true;
    };

    if draw_border {
        draw_fitted_left_border(buf, area, skip_rows, full_rows);
    }
    if centered && full_cols < available.width {
        available.x += (available.width - full_cols) / 2;
    }
    let render_area = Rect {
        x: available.x,
        y: available.y,
        width: visible_cols,
        height: visible_rows,
    };
    let viewport = ViewportState {
        scroll_x_px: 0,
        scroll_y_px,
        view_w_px: source.width(),
        view_h_px: crop_h_px,
    };

    {
        let mut state = IMAGE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let needs_reset = state
            .get(&hash)
            .map(|state| {
                state.resize_mode != ResizeMode::FitViewport
                    || state.source_path.as_path() != source_path.as_path()
            })
            .unwrap_or(false);
        if needs_reset {
            state.remove(&hash);
        }
        if let Some(image_state) = state.get_mut(hash)
            && image_state.last_viewport == Some(viewport)
        {
            if let Ok(mut debug) = MERMAID_DEBUG.lock() {
                debug.stats.image_state_hits += 1;
                debug.stats.fit_state_reuse_hits += 1;
            }
            if !render_stateful_image_safe(
                hash,
                render_area,
                buf,
                &mut image_state.protocol,
                Resize::Fit(None),
            ) {
                return false;
            }
            image_state.last_area = Some(render_area);
            return true;
        }
    }

    // Non-Kitty protocols must encode a new payload when the visible slice
    // changes, but the expensive full-image decode and scale have already been
    // completed off-thread and retained in FITTED_SOURCE_CACHE.
    let cropped = source.crop_imm(0, scroll_y_px, source.width(), crop_h_px);
    let source_bytes = cropped.as_bytes().len();
    let protocol = protocol::new_resize_protocol(picker, cropped);
    if let Ok(mut debug) = MERMAID_DEBUG.lock() {
        debug.stats.image_state_misses += 1;
        debug.stats.fit_protocol_rebuilds += 1;
    }

    let mut state = IMAGE_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    state.insert(
        hash,
        ImageState {
            protocol,
            source_path,
            source_bytes,
            last_area: Some(render_area),
            resize_mode: ResizeMode::FitViewport,
            last_crop_top: false,
            last_viewport: Some(viewport),
        },
    );
    let Some(image_state) = state.get_mut(hash) else {
        return false;
    };
    render_stateful_image_safe(
        hash,
        render_area,
        buf,
        &mut image_state.protocol,
        Resize::Fit(None),
    )
}

/// Render an inline raster image scaled-to-fit a fixed placeholder box, with
/// stable pixels while scrolling.
///
/// `target_cols`/`target_rows` describe the full placeholder geometry computed
/// at prepare time; `skip_rows` is how many of the image's top rows are
/// scrolled off-screen. On Kitty this reuses one transmitted image and just
/// re-addresses rows via unicode placeholders, so partial visibility never
/// rescales or retransmits. Other protocols reuse a pre-scaled source and only
/// crop/re-encode when the visible row slice changes. Returns true when handled;
/// callers should fall back to `render_image_widget_fit` on an actual failure.
#[allow(clippy::too_many_arguments)]
pub fn render_image_widget_fit_stable(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    target_cols: u16,
    target_rows: u16,
    skip_rows: u16,
    centered: bool,
    draw_border: bool,
) -> bool {
    if VIDEO_EXPORT_MODE.load(Ordering::Relaxed) {
        return true;
    }

    let buf_area = *buf.area();
    let area = area.intersection(buf_area);
    if area.width == 0 || area.height == 0 {
        return false;
    }

    let border_width = if draw_border { BORDER_WIDTH } else { 0 };
    if area.width <= border_width {
        return false;
    }

    let picker = match PICKER.get().and_then(|p| p.as_ref()) {
        Some(picker) => picker,
        None => return false,
    };
    // Hot path: runs on the UI thread for every visible image every frame.
    // The in-memory-only lookup avoids a per-frame `path.exists()` stat; a
    // genuinely missing file degrades gracefully below when the source decode
    // fails and the caller falls back to the per-area fit renderer.
    let cached = match get_cached_diagram_in_memory(hash) {
        Some(cached) => cached,
        None => return false,
    };
    if picker.protocol_type() != ProtocolType::Kitty {
        return render_non_kitty_fit_stable(
            hash,
            area,
            buf,
            target_cols,
            target_rows,
            skip_rows,
            centered,
            draw_border,
            picker,
            cached,
        );
    }
    let source_path = cached.path;
    let font_size = picker.font_size();
    let fit_cols = target_cols.saturating_sub(border_width);
    let state_hash = kitty_state::state_hash(hash, Some((fit_cols, target_rows)), font_size);

    // Hot path: steady-state frames hit the already-transmitted state without
    // ever touching (or re-decoding) the source image.
    let placement =
        probe_kitty_fit_state(state_hash, &source_path, fit_cols, target_rows, font_size).or_else(
            || {
                let source = load_source_image(hash, &source_path)?;
                let placement = ensure_kitty_fit_state(
                    state_hash,
                    &source_path,
                    source.as_ref(),
                    fit_cols,
                    target_rows,
                    font_size,
                );
                drop(source);
                release_source_image(hash, &source_path);
                placement
            },
        );
    let Some((_, full_cols, full_rows)) = placement else {
        return false;
    };

    if !protocol::use_classic_kitty()
        && !can_use_kitty_virtual_viewport(full_cols, full_rows, 0, skip_rows)
    {
        return false;
    }

    let mut image_area = Rect {
        x: area.x + border_width,
        y: area.y,
        width: area.width - border_width,
        height: area.height,
    };
    if draw_border {
        // Border hugs the fitted image: rounded ends, and no line beyond the
        // image's last row even when the placeholder estimate ran taller.
        draw_fitted_left_border(buf, area, skip_rows, full_rows);
    }
    if image_area.width == 0 || image_area.height == 0 {
        return true;
    }
    if centered && full_cols < image_area.width {
        let x_offset = (image_area.width - full_cols) / 2;
        image_area.x += x_offset;
        image_area.width -= x_offset;
    }

    let visible_width = image_area.width.min(full_cols);
    let visible_height = image_area.height.min(full_rows.saturating_sub(skip_rows));

    if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
        dbg.stats.image_state_hits += 1;
        dbg.stats.fit_state_reuse_hits += 1;
    }

    render_kitty_virtual_viewport(
        state_hash,
        image_area,
        buf,
        0,
        skip_rows,
        visible_width,
        visible_height,
    )
}
