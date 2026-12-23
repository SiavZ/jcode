// Purpose: Report render statistics, cache entries, disk usage and estimated working memory.
// Invariants: Keep live cache sizes distinct from cumulative counters and label estimated byte counts separately.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/layout_cache.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// ├── crates/jcode-tui-mermaid/src/svg_size.rs
// ├── external: base64 [runtime]
// ├── external: image [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_cross_width_parity.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_memory_probe.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_pixel_parity.rs
// ├── crates/jcode-tui-mermaid/tests/layout_cache_resize_probe.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
use super::*;

pub fn debug_stats() -> MermaidDebugStats {
    let mut out = if let Ok(state) = MERMAID_DEBUG.lock() {
        state.stats.clone()
    } else {
        MermaidDebugStats::default()
    };

    // Fill runtime fields
    if let Ok(cache) = RENDER_CACHE.lock() {
        out.cache_entries = cache.entries.len();
        out.cache_dir = Some(cache.cache_dir.to_string_lossy().to_string());
    }
    if let Ok(pending) = PENDING_RENDER_REQUESTS.lock() {
        out.deferred_pending = pending.len();
    }
    let (layout_entries, layout_bytes) = layout_cache_usage();
    out.layout_cache_entries = layout_entries;
    out.layout_cache_limit = LAYOUT_CACHE_MAX;
    out.layout_cache_approx_bytes = layout_bytes;
    out.deferred_epoch = deferred_render_epoch();
    out.protocol = protocol_type().map(|p| format!("{:?}", p));
    out.render_size_backend = render_size_backend();
    out
}

pub fn reset_debug_stats() {
    if let Ok(mut debug) = MERMAID_DEBUG.lock() {
        debug.stats = MermaidDebugStats::default();
    }
}

pub fn debug_stats_json() -> Option<serde_json::Value> {
    serde_json::to_value(debug_stats()).ok()
}

pub fn debug_cache() -> Vec<MermaidCacheEntry> {
    if let Ok(cache) = RENDER_CACHE.lock() {
        return cache
            .entries
            .iter()
            .map(|((hash, _profile), diagram)| MermaidCacheEntry {
                hash: format!("{:016x}", hash),
                path: diagram.path.to_string_lossy().to_string(),
                width: diagram.width,
                height: diagram.height,
            })
            .collect();
    }
    Vec::new()
}

pub fn debug_memory_profile() -> MermaidMemoryProfile {
    let process_mem = crate::process_memory_snapshot();
    let mut out = MermaidMemoryProfile {
        process_rss_bytes: process_mem.rss_bytes,
        process_peak_rss_bytes: process_mem.peak_rss_bytes,
        process_virtual_bytes: process_mem.virtual_bytes,
        render_cache_limit: RENDER_CACHE_MAX,
        image_state_limit: IMAGE_STATE_MAX,
        image_state_source_limit_bytes: IMAGE_STATE_MAX_SOURCE_BYTES,
        source_cache_limit: SOURCE_CACHE_MAX,
        source_cache_limit_bytes: SOURCE_CACHE_MAX_BYTES,
        fitted_source_cache_limit: FITTED_SOURCE_CACHE_MAX,
        fitted_source_cache_limit_bytes: FITTED_SOURCE_CACHE_MAX_BYTES,
        kitty_viewport_state_limit: KITTY_VIEWPORT_STATE_MAX,
        kitty_pending_transmit_limit_bytes: KITTY_VIEWPORT_PENDING_MAX_BYTES,
        active_diagrams_limit: ACTIVE_DIAGRAMS_MAX,
        cache_disk_limit_bytes: CACHE_MAX_SIZE_BYTES,
        cache_disk_max_age_secs: CACHE_MAX_AGE_SECS,
        ..MermaidMemoryProfile::default()
    };

    let mut cache_dir: Option<PathBuf> = None;
    if let Ok(cache) = RENDER_CACHE.lock() {
        out.render_cache_entries = cache.entries.len();
        out.render_cache_metadata_estimate_bytes = cache
            .entries
            .values()
            .map(|diagram| {
                (std::mem::size_of::<CachedDiagram>() as u64)
                    .saturating_add(diagram.path.to_string_lossy().len() as u64)
                    .saturating_add(24)
            })
            .sum();
        cache_dir = Some(cache.cache_dir.clone());
    }

    if let Some(dir) = cache_dir.as_deref() {
        let (count, bytes) = scan_cache_dir_png_usage(dir);
        out.cache_disk_png_files = count;
        out.cache_disk_png_bytes = bytes;
    }

    if let Ok(state) = IMAGE_STATE.lock() {
        out.image_state_entries = state.entries.len();
        out.image_state_protocol_min_estimate_bytes = state.total_source_bytes as u64;
    }

    if let Ok(source) = SOURCE_CACHE.lock() {
        out.source_cache_entries = source.entries.len();
        out.source_cache_decoded_estimate_bytes = source.total_decoded_bytes as u64;
    }

    if let Ok(fitted) = FITTED_SOURCE_CACHE.lock() {
        out.fitted_source_cache_entries = fitted.entries.len();
        out.fitted_source_cache_decoded_bytes = fitted.total_decoded_bytes as u64;
    }

    if let Ok(kitty) = KITTY_VIEWPORT_STATE.lock() {
        out.kitty_viewport_state_entries = kitty.entries.len();
        out.kitty_pending_transmit_bytes = kitty.total_pending_transmit_bytes as u64;
    }

    out.active_diagrams = active_diagram_count();

    let (layout_entries, layout_bytes) = layout_cache_usage();
    out.layout_cache_entries = layout_entries;
    out.layout_cache_limit = LAYOUT_CACHE_MAX;
    out.layout_cache_approx_bytes = layout_bytes;

    out.mermaid_working_set_estimate_bytes = out
        .render_cache_metadata_estimate_bytes
        .saturating_add(out.image_state_protocol_min_estimate_bytes)
        .saturating_add(out.source_cache_decoded_estimate_bytes)
        .saturating_add(out.fitted_source_cache_decoded_bytes)
        .saturating_add(out.kitty_pending_transmit_bytes)
        .saturating_add(layout_bytes);

    out
}

fn scan_cache_dir_png_usage(cache_dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return (0, 0);
    };

    let mut file_count = 0usize;
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "png") {
            file_count += 1;
            if let Ok(meta) = entry.metadata() {
                total_bytes = total_bytes.saturating_add(meta.len());
            }
        }
    }
    (file_count, total_bytes)
}

#[cfg_attr(test, allow(dead_code))]
#[cfg(test)]
fn parse_proc_status_kib_line(line: &str, key: &str) -> Option<u64> {
    let rest = line.strip_prefix(key)?.trim();
    let value_kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
    Some(value_kib.saturating_mul(1024))
}

#[cfg(test)]
#[cfg_attr(test, allow(dead_code))]
pub(super) fn parse_proc_status_value_bytes(status: &str, key: &str) -> Option<u64> {
    status
        .lines()
        .find_map(|line| parse_proc_status_kib_line(line, key))
}

/// Synthesize a base64 PNG payload of `(w, h)` pixels with a per-image gradient
/// so each benchmark image is a distinct content hash.
pub(super) fn synth_png_b64(seed: u32, w: u32, h: u32) -> String {
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let r = ((x.wrapping_add(seed)) % 256) as u8;
        let g = ((y.wrapping_add(seed.wrapping_mul(7))) % 256) as u8;
        let b = ((x ^ y).wrapping_add(seed.wrapping_mul(13)) % 256) as u8;
        *px = image::Rgba([r, g, b, 255]);
    }
    let dynimg = image::DynamicImage::ImageRgba8(img);
    let mut bytes: Vec<u8> = Vec::new();
    {
        use image::ImageEncoder as _;
        let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
        let _ = encoder.write_image(dynimg.as_bytes(), w, h, image::ExtendedColorType::Rgba8);
    }
    base64::engine::general_purpose::STANDARD.encode(&bytes)
}
