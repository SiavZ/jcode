// Purpose: Encode image uploads and deletion commands and prepare reusable zoom or fit allocations.
// Invariants: Use distinct process-local identifiers and reuse original PNG bytes when pixels are unchanged.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/image_source.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/protocol.rs
// ├── external: base64 [runtime]
// └── external: image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/kitty_placeholders.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// └── crates/jcode-tui-mermaid/src/pinned_viewport.rs
use super::*;

pub(super) fn kitty_viewport_unique_id(hash: u64) -> u32 {
    let _ = hash;
    loop {
        let sequence = NEXT_KITTY_IMAGE_ID.fetch_add(1, Ordering::Relaxed) & 0x00FF_FFFF;
        if sequence != 0 {
            // Reserve the 0x4Axxxxxx namespace ('J') for jcode's custom virtual
            // placements so these ids do not collide with ratatui-image's Kitty
            // protocol states in the same terminal process.
            return 0x4A00_0000 | sequence;
        }
    }
}

fn kitty_is_tmux() -> bool {
    jcode_env::var("TERM").is_ok_and(|term| term.starts_with("tmux"))
        || jcode_env::var("TERM_PROGRAM").is_ok_and(|term_program| term_program == "tmux")
}

pub(super) fn kitty_transmit_payload(bytes: &[u8], id: u32, format: &str) -> String {
    use std::fmt::Write as _;

    let (start, escape, end) = Parser::escape_tmux(kitty_is_tmux());
    let chunks = bytes.chunks(4096 / 4 * 3);
    let chunk_count = chunks.len();
    let encoded_len = bytes.len().saturating_add(2) / 3 * 4;
    let mut data = String::with_capacity(
        start
            .len()
            .saturating_add(end.len())
            .saturating_add(encoded_len)
            .saturating_add(chunk_count.saturating_mul(48)),
    );
    data.push_str(start);
    for (i, chunk) in chunks.enumerate() {
        data.push_str(escape);

        match i {
            0 => {
                let more = if chunk_count > 1 { 1 } else { 0 };
                let action = if protocol::use_classic_kitty() {
                    "a=t"
                } else {
                    "a=T,U=1"
                };
                let _ = write!(data, "_Gq=2,i={id},{action},{format},t=d,m={more};");
            }
            n if n + 1 == chunk_count => {
                data.push_str("_Gq=2,m=0;");
            }
            _ => {
                data.push_str("_Gq=2,m=1;");
            }
        }
        base64::engine::general_purpose::STANDARD.encode_string(chunk, &mut data);
        data.push_str(escape);
        data.push('\\');
    }
    data.push_str(end);

    data
}

pub(super) fn kitty_delete_image_payload(id: u32) -> String {
    use std::fmt::Write as _;

    let (start, escape, end) = Parser::escape_tmux(kitty_is_tmux());
    let mut data = String::with_capacity(start.len() + end.len() + 48);
    data.push_str(start);
    data.push_str(escape);
    let _ = write!(data, "_Gq=2,a=d,d=I,i={id}");
    data.push_str(escape);
    data.push('\\');
    data.push_str(end);
    data
}

pub(super) fn take_kitty_delete_payloads() -> String {
    let ids = take_kitty_delete_ids();
    let mut payloads = String::with_capacity(ids.len().saturating_mul(48));
    for id in ids {
        payloads.push_str(&kitty_delete_image_payload(id));
    }
    payloads
}

pub(super) fn kitty_transmit_virtual(img: &DynamicImage, id: u32) -> String {
    // Kitty accepts PNG payloads directly (`f=100`). Mermaid and generated
    // images compress especially well, while the previous raw RGBA upload sent
    // width*height*4 bytes plus base64 overhead. A 780x585 sequence diagram was
    // 97 KiB as PNG but 2.4 MiB as base64 RGBA; a zoomed side-panel image could
    // exceed 20 MiB and block the terminal flush for several seconds.
    let mut png = std::io::Cursor::new(Vec::new());
    if img.write_to(&mut png, image::ImageFormat::Png).is_ok() {
        return kitty_transmit_payload(png.get_ref(), id, "f=100");
    }

    // Encoding should only fail for an unsupported in-memory image shape. Keep
    // the raw path as a defense-in-depth fallback rather than dropping the image.
    let (w, h) = (img.width(), img.height());
    let rgba = img.to_rgba8();
    kitty_transmit_payload(rgba.as_raw(), id, &format!("f=32,s={w},v={h}"))
}

/// Reuse an already-compressed PNG when the transmitted pixels are byte-for-byte
/// the on-disk source. This avoids a full DynamicImage -> PNG deflate pass for
/// unscaled Mermaid diagrams and small PNG screenshots.
pub(super) fn kitty_transmit_png_path(path: &Path, id: u32) -> Option<String> {
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    Some(kitty_transmit_payload(&bytes, id, "f=100"))
}

fn kitty_scaled_image_for_zoom(source: &DynamicImage, zoom_percent: u8) -> Cow<'_, DynamicImage> {
    use image::imageops::FilterType;

    let zoom = zoom_percent.clamp(50, 200) as u32;
    if zoom == 100 {
        return Cow::Borrowed(source);
    }

    let scaled_w = ((source.width() as u64).saturating_mul(zoom as u64) / 100)
        .max(1)
        .min(u32::MAX as u64) as u32;
    let scaled_h = ((source.height() as u64).saturating_mul(zoom as u64) / 100)
        .max(1)
        .min(u32::MAX as u64) as u32;
    Cow::Owned(source.resize_exact(scaled_w, scaled_h, FilterType::Nearest))
}

pub(super) fn ensure_kitty_viewport_state(
    hash: u64,
    source_path: &Path,
    source: &DynamicImage,
    zoom_percent: u8,
    font_size: (u16, u16),
) -> Option<(u32, u16, u16)> {
    let zoom_percent = zoom_percent.clamp(50, 200);
    let mut cache = KITTY_VIEWPORT_STATE.lock().ok()?;
    if let Some(state) = cache.get_mut(hash)
        && state.source_path == source_path
        && state.zoom_percent == zoom_percent
        && state.font_size == font_size
        && state.fit_target.is_none()
    {
        return Some((state.unique_id, state.full_cols, state.full_rows));
    }

    let scaled = kitty_scaled_image_for_zoom(source, zoom_percent);
    let (full_cols, full_rows) = cell_rect_for_image(&scaled, font_size);
    if full_cols == 0 || full_rows == 0 {
        return None;
    }

    let unique_id = cache
        .get_mut(hash)
        .filter(|_| !protocol::use_classic_kitty())
        .map(|state| state.unique_id)
        .unwrap_or_else(|| kitty_viewport_unique_id(hash));

    let pending_transmit = if zoom_percent == 100 {
        kitty_transmit_png_path(source_path, unique_id)
            .unwrap_or_else(|| kitty_transmit_virtual(&scaled, unique_id))
    } else {
        kitty_transmit_virtual(&scaled, unique_id)
    };
    let pending_transmit_bytes = pending_transmit.len();
    cache.insert(
        hash,
        KittyViewportState {
            source_path: source_path.to_path_buf(),
            zoom_percent,
            font_size,
            unique_id,
            full_cols,
            full_rows,
            pixel_size: (scaled.width(), scaled.height()),
            pending_transmit: Some(pending_transmit),
            pending_transmit_bytes,
            fit_target: None,
        },
    );

    if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
        dbg.stats.viewport_protocol_rebuilds += 1;
    }

    cache
        .get_mut(hash)
        .map(|state| (state.unique_id, state.full_cols, state.full_rows))
}

/// Ensure Kitty virtual-placement state for an inline raster image scaled once
/// to fit `(target_cols, target_rows)`. Unlike the zoomable diagram viewport,
/// the scaled size is fixed by the placeholder geometry, so partial visibility
/// during scrolling reuses the already-transmitted pixels and only re-addresses
/// rows via unicode placeholders (no per-frame rescale or retransmit).
pub(super) fn ensure_kitty_fit_state(
    hash: u64,
    source_path: &Path,
    source: &DynamicImage,
    target_cols: u16,
    target_rows: u16,
    font_size: (u16, u16),
) -> Option<(u32, u16, u16)> {
    if target_cols == 0 || target_rows == 0 {
        return None;
    }
    // Fast path: the state already matches. Hold the lock only for this cheap
    // probe, never across the expensive scale/transmit below.
    let existing_unique_id = {
        let mut cache = KITTY_VIEWPORT_STATE.lock().ok()?;
        if let Some(state) = cache.get_mut(hash) {
            if state.source_path == source_path
                && state.font_size == font_size
                && state.fit_target == Some((target_cols, target_rows))
            {
                return Some((state.unique_id, state.full_cols, state.full_rows));
            }
            Some(state.unique_id)
        } else {
            None
        }
    };

    // Heavy work (resize + RGBA conversion + base64 transmit encoding) runs
    // WITHOUT holding KITTY_VIEWPORT_STATE. The off-thread prewarm worker calls
    // this, and the UI thread's per-frame `probe_kitty_fit_state` needs that
    // same lock; holding it across the encode would serialize the prewarm
    // worker against every scroll frame and reintroduce the very stall the
    // off-thread prewarm exists to avoid.
    let scaled = scale_to_fit_box(source, target_cols, target_rows, font_size);
    let (full_cols, full_rows) = cell_rect_for_image(&scaled, font_size);
    if full_cols == 0 || full_rows == 0 {
        return None;
    }
    let unique_id = existing_unique_id
        .filter(|_| !protocol::use_classic_kitty())
        .unwrap_or_else(|| kitty_viewport_unique_id(hash));
    let pending_transmit = if matches!(&scaled, Cow::Borrowed(_)) {
        kitty_transmit_png_path(source_path, unique_id)
            .unwrap_or_else(|| kitty_transmit_virtual(&scaled, unique_id))
    } else {
        kitty_transmit_virtual(&scaled, unique_id)
    };
    let pending_transmit_bytes = pending_transmit.len();

    let mut cache = KITTY_VIEWPORT_STATE.lock().ok()?;
    // Re-check under the lock: another thread may have built matching state
    // while we were encoding. If so, reuse it and drop our redundant transmit.
    if let Some(state) = cache.get_mut(hash)
        && state.source_path == source_path
        && state.font_size == font_size
        && state.fit_target == Some((target_cols, target_rows))
    {
        return Some((state.unique_id, state.full_cols, state.full_rows));
    }

    cache.insert(
        hash,
        KittyViewportState {
            source_path: source_path.to_path_buf(),
            zoom_percent: 100,
            font_size,
            unique_id,
            full_cols,
            full_rows,
            pixel_size: (scaled.width(), scaled.height()),
            pending_transmit: Some(pending_transmit),
            pending_transmit_bytes,
            fit_target: Some((target_cols, target_rows)),
        },
    );

    if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
        dbg.stats.fit_protocol_rebuilds += 1;
    }

    cache
        .get_mut(hash)
        .map(|state| (state.unique_id, state.full_cols, state.full_rows))
}
