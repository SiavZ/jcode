// Purpose: Exercise zoom, profile scoping, cache budgets and warm image scrolling.
// Invariants: Check decoded bytes and filesystem activity as well as visible crop geometry.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_tests/part_02.rs
// ├── crates/jcode-tui-mermaid/build.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/deferred.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_cache_render.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_debug.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_inline.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// ├── crates/jcode-tui-mermaid/src/render_files.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// ├── crates/jcode-tui-mermaid/src/widget_fit.rs
// ├── external: base64 [test]
// ├── external: image [test]
// └── external: ratatui [test]
#[test]
fn precise_viewport_accepts_high_auto_zoom_without_panicking() {
    let area = ratatui::prelude::Rect::new(0, 0, 40, 20);
    let mut buf = ratatui::buffer::Buffer::empty(area);

    // No picker/cache is installed in this unit test, so rendering returns 0.
    // The important regression coverage is that the high-zoom precise API is
    // accepted and follows the normal graceful early-return path.
    assert_eq!(
        super::render_image_widget_viewport_precise(0xdef, area, &mut buf, 12, 0, 1000, false),
        0
    );
}

#[test]
fn viewport_crop_resize_scales_complete_zoomed_crops_to_fill_destination() {
    // A high-zoom fit-fill viewport crops a small source rectangle, then must
    // scale that crop back up to the destination cell area. Rendering it with
    // Fit caused the pane to report fit-fill while visually staying tiny.
    assert!(super::viewport_render::viewport_crop_should_scale_to_area(
        280, 180, 280, 180
    ));

    // When the requested viewport is larger than the source on an axis, the
    // crop is the whole remaining source image. That case should keep aspect
    // ratio instead of stretching a non-cropped image.
    assert!(!super::viewport_render::viewport_crop_should_scale_to_area(
        280, 120, 280, 180
    ));
    assert!(!super::viewport_render::viewport_crop_should_scale_to_area(
        200, 180, 280, 180
    ));
}

#[test]
fn preferred_aspect_ratio_context_is_scoped_and_bucketed() {
    assert_eq!(super::current_preferred_aspect_ratio_bucket(), None);

    let outer = super::with_preferred_aspect_ratio(Some(0.75), || {
        assert_eq!(super::current_preferred_aspect_ratio_bucket(), Some(750));
        super::with_preferred_aspect_ratio(Some(1.25), || {
            assert_eq!(super::current_preferred_aspect_ratio_bucket(), Some(1250));
        });
        super::current_preferred_aspect_ratio_bucket()
    });

    assert_eq!(outer, Some(750));
    assert_eq!(super::current_preferred_aspect_ratio_bucket(), None);
}

#[test]
fn preferred_aspect_ratio_adjusts_render_height_without_changing_width_bucket() {
    let (default_width, default_height) = super::calculate_render_size(6, 5, Some(80));
    let (profile_width, profile_height) = super::with_preferred_aspect_ratio(Some(0.5), || {
        super::calculate_render_size(6, 5, Some(80))
    });

    assert_eq!(profile_width, default_width);
    assert!(
        profile_height > default_height,
        "portrait side-pane aspect should request a taller render: default={default_height}, profiled={profile_height}"
    );
    assert!((profile_width / profile_height - 0.5).abs() < 0.01);
}

#[test]
fn deferred_render_supersedes_prefix_stream_updates_only() {
    let partial = "flowchart TD\nA[Start] --> B[In progress]";
    let extended = "flowchart TD\nA[Start] --> B[In progress]\nB --> C[Done]";

    assert!(super::deferred::is_likely_stream_update(partial, extended));
    assert!(super::deferred::is_likely_stream_update(extended, partial));

    assert!(!super::deferred::is_likely_stream_update(
        "flowchart TD\nA[Start] --> B[One]",
        "flowchart TD\nA[Start] --> C[Different]",
    ));
    assert!(!super::deferred::is_likely_stream_update(
        "flowchart TD\nA",
        "flowchart TD\nA[short]",
    ));
}

#[cfg(all(feature = "mmdr-size-api", mmdr_size_api_available))]
#[test]
fn mmdr_size_api_fits_natural_aspect_into_target_canvas() {
    let _stats_guard = render_stats_test_lock();
    super::reset_debug_stats();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    // Wide linear chain: natural layout is much wider than the ~4:3 target
    // box, so forcing the raw target canvas would letterbox ~80% of the PNG
    // with transparent padding above and below the ink.
    let content =
        format!("flowchart LR\nA[Start {unique}] --> B[Step] --> C[Step] --> D[Step] --> E[End]");

    let result = super::render_mermaid_untracked(&content, Some(100));
    let (width, height) = match result {
        super::RenderResult::Image { width, height, .. } => (width, height),
        super::RenderResult::Error(error) => panic!("render failed: {error}"),
    };
    let stats = super::debug_stats();

    let target_width = stats.last_target_width.expect("target width");
    let target_height = stats.last_target_height.expect("target height");
    let measured_width = stats.last_measured_width.expect("measured width");
    let measured_height = stats.last_measured_height.expect("measured height");
    let viewbox_width = stats.last_viewbox_width.unwrap_or_default();
    let viewbox_height = stats.last_viewbox_height.unwrap_or_default();
    assert!(viewbox_width > 0);
    assert!(viewbox_height > 0);

    // Output canvas must fit inside the requested box (small rounding slack).
    assert!(
        measured_width <= target_width + 1 && measured_height <= target_height + 1,
        "measured {measured_width}x{measured_height} exceeds target {target_width}x{target_height}"
    );
    // The canvas must hug the ink: output aspect matches the natural viewbox
    // aspect instead of the target box aspect (no letterboxing).
    let measured_ratio = measured_width as f64 / measured_height.max(1) as f64;
    let natural_ratio = viewbox_width as f64 / viewbox_height.max(1) as f64;
    assert!(
        (measured_ratio - natural_ratio).abs() / natural_ratio < 0.05,
        "output aspect {measured_ratio:.3} should match natural aspect {natural_ratio:.3}"
    );
    // The binding axis should reach the target box (fit, not shrink-only).
    assert!(
        measured_width + 1 >= target_width || measured_height + 1 >= target_height,
        "fit should touch the target box on one axis: measured {measured_width}x{measured_height}, target {target_width}x{target_height}"
    );
    assert_eq!(Some(width), stats.last_measured_width);
    assert_eq!(Some(height), stats.last_measured_height);
}

/// Regression guard for inline-image scroll latency.
///
/// The transcript-scroll hot path must not pay a filesystem stat syscall per
/// visible/prefetched image per frame, and steady-state re-scrolling within the
/// cache working set must not trigger Kitty fit-state rebuilds (synchronous
/// decode + scale + base64 re-transmit). Both showed up as p95/max frame spikes
/// of 11-35ms while scrolling a screenshot-heavy transcript before the fix; this
/// test pins the corrected steady-state behavior via the image-scroll benchmark.
#[test]
fn image_scroll_steady_state_has_no_per_frame_stats_or_rebuilds() {
    let _stats_guard = render_stats_test_lock();
    // 60 images > the historical fit-state cap (24); 800 frames is plenty of
    // steady-state scrolling to surface any per-frame stat/rebuild regression.
    let result = super::debug_image_scroll_benchmark(60, 800, 3);

    // Only meaningful when the Kitty stable-fit path is active (it is, because
    // the benchmark forces a Kitty picker). If for some reason it is not, the
    // readiness path reports Unsupported and there is nothing to assert.
    if result.protocol.as_deref() != Some("Kitty") {
        return;
    }

    assert_eq!(
        result.cache_stat_syscalls, 0,
        "steady-state image scroll must perform zero render-cache stat syscalls, got {} ({:.2}/frame)",
        result.cache_stat_syscalls, result.cache_stat_syscalls_per_frame
    );
    assert_eq!(
        result.fit_protocol_rebuilds, 0,
        "steady-state image scroll must not rebuild Kitty fit-state (cache thrash), got {}",
        result.fit_protocol_rebuilds
    );
    // Every visible image should hit the cheap reuse path each frame.
    assert_eq!(
        result.fit_state_reuse_hits,
        (result.frames * result.visible_per_frame) as u64,
        "expected one cheap fit-state reuse per visible image per frame"
    );
    assert_eq!(
        result.retained_source_cache_decoded_bytes, 0,
        "Kitty owns transmitted pixels, so decoded full sources should be released"
    );
    assert!(
        result.retained_image_state_source_bytes <= crate::IMAGE_STATE_MAX_SOURCE_BYTES as u64,
        "protocol source memory must remain within its byte budget"
    );
}

#[test]
fn warm_fit_draws_do_not_stat_the_render_cache() {
    let _stats_guard = render_stats_test_lock();
    use base64::Engine as _;
    use image::ImageEncoder as _;

    crate::force_test_kitty_picker();
    let image = image::RgbaImage::from_pixel(32, 16, image::Rgba([17, 29, 43, 255]));
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(image.as_raw(), 32, 16, image::ExtendedColorType::Rgba8)
        .expect("encode fixture");
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    let (hash, _, _) = crate::materialize_inline_image("image/png", &b64).expect("materialize");
    let area = ratatui::layout::Rect::new(0, 0, 20, 6);
    let mut buf = ratatui::buffer::Buffer::empty(area);

    // The first expanded draw may probe disk once for a wider cached rendition.
    // Measure after that preference decision has been memoized: steady-state
    // draws must never repeat the lookup.
    crate::render_image_widget_fit(hash, area, &mut buf, false, true);
    let before = crate::cache_stat_syscalls();
    crate::render_image_widget_fit(hash, area, &mut buf, false, true);
    crate::render_image_widget_fit(hash, area, &mut buf, false, true);
    assert_eq!(
        crate::cache_stat_syscalls() - before,
        0,
        "warm draw paths must stay entirely in memory"
    );
}

/// `evict_old_cache` used to look only at `*.png`, so inline images cached in
/// their source container format (`{hash}_inline.jpg` etc.) were never evicted
/// and leaked on disk forever. The recognized-extension list must cover every
/// extension `inline_image_extension` can produce.
#[test]
fn cache_eviction_recognizes_every_inline_extension() {
    for media_type in [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/bmp",
        "image/x-icon",
        "application/octet-stream", // falls back to "img"
    ] {
        let ext = crate::inline_image::mermaid_inline_extension_for_test(media_type);
        assert!(
            crate::render_files::CACHE_FILE_EXTENSIONS.contains(&ext),
            "extension {ext:?} (from {media_type}) is written to the cache dir \
             but would never be evicted by evict_old_cache"
        );
    }
}

/// The bounded bookkeeping insert must clear-and-restart instead of growing
/// past its cap, while still recording the newest entry.
#[test]
fn bounded_bookkeeping_insert_caps_map_growth() {
    let mut map: std::collections::HashMap<u64, u32> = std::collections::HashMap::new();
    for hash in 0..(crate::RENDER_BOOKKEEPING_MAX as u64 * 2) {
        crate::bounded_bookkeeping_insert(&mut map, hash, 0);
        assert!(
            map.len() <= crate::RENDER_BOOKKEEPING_MAX,
            "bookkeeping map exceeded its cap at {} entries",
            map.len()
        );
    }
    let last = crate::RENDER_BOOKKEEPING_MAX as u64 * 2 - 1;
    assert!(map.contains_key(&last), "newest entry must survive insert");
    // Re-inserting an existing key at the cap must not clear the map.
    let before = map.len();
    crate::bounded_bookkeeping_insert(&mut map, last, 1);
    assert_eq!(map.len(), before, "existing-key update must not clear");
}

#[test]
fn source_image_cache_enforces_decoded_byte_budget() {
    let mut cache = crate::SourceImageCache::new();
    let accounted = crate::SOURCE_CACHE_MAX_BYTES / 2 + 1;
    for hash in 1..=2u64 {
        cache.insert_with_decoded_bytes(
            hash,
            std::path::PathBuf::from(format!("source-{hash}.png")),
            image::DynamicImage::new_rgba8(1, 1),
            accounted,
        );
    }
    assert!(cache.total_decoded_bytes <= crate::SOURCE_CACHE_MAX_BYTES);
    assert_eq!(cache.entries.len(), 1, "oldest decoded source should evict");
    assert!(cache.entries.contains_key(&2));

    let mut oversized = crate::SourceImageCache::new();
    oversized.insert_with_decoded_bytes(
        9,
        std::path::PathBuf::from("oversized.png"),
        image::DynamicImage::new_rgba8(1, 1),
        crate::SOURCE_CACHE_MAX_BYTES + 1,
    );
    assert_eq!(
        oversized.entries.len(),
        1,
        "single oversized source must remain drawable"
    );
}

#[test]
fn fitted_source_cache_enforces_budget_and_replaces_resize_variants() {
    let mut cache = crate::FittedSourceCache::new();
    let accounted = crate::FITTED_SOURCE_CACHE_MAX_BYTES / 2 + 1;
    for hash in 1..=2u64 {
        let key = crate::FittedSourceKey {
            hash,
            target_cols: 80,
            target_rows: 16,
            font_size: (8, 16),
        };
        cache.insert_with_decoded_bytes(
            key,
            std::path::PathBuf::from(format!("fitted-{hash}.png")),
            image::DynamicImage::new_rgba8(1, 1),
            accounted,
        );
    }
    assert!(cache.total_decoded_bytes <= crate::FITTED_SOURCE_CACHE_MAX_BYTES);
    assert_eq!(cache.entries.len(), 1, "oldest fitted source should evict");
    assert!(cache.entries.keys().any(|key| key.hash == 2));

    let replacement = crate::FittedSourceKey {
        hash: 2,
        target_cols: 96,
        target_rows: 20,
        font_size: (8, 16),
    };
    cache.insert_with_decoded_bytes(
        replacement,
        std::path::PathBuf::from("fitted-2.png"),
        image::DynamicImage::new_rgba8(1, 1),
        4,
    );
    assert_eq!(
        cache.entries.keys().filter(|key| key.hash == 2).count(),
        1,
        "terminal resize must replace rather than accumulate fitted variants"
    );
    assert!(cache.entries.contains_key(&replacement));
}

#[test]
fn fitted_scroll_crop_tracks_arbitrary_middle_rows_without_rescaling() {
    // 800x320 at 10x20 pixels/cell occupies 80x16 cells. Scrolling four
    // rows down into a five-row viewport must crop source pixels 80..180, not
    // squeeze the full image or jump to its bottom edge.
    assert_eq!(
        super::inline_fit::fitted_scroll_crop(800, 320, (10, 20), 80, 5, 4),
        Some((80, 100, 80, 5))
    );
    // The final partial row is bounded by the actual source height.
    assert_eq!(
        super::inline_fit::fitted_scroll_crop(800, 305, (10, 20), 80, 4, 15),
        Some((300, 5, 80, 1))
    );
    assert_eq!(
        super::inline_fit::fitted_scroll_crop(800, 320, (10, 20), 80, 5, 16),
        None,
        "rows entirely below the fitted image should remain blank"
    );
}

#[test]
fn image_state_cache_enforces_source_byte_budget() {
    crate::force_test_kitty_picker();
    let picker = crate::PICKER
        .get()
        .and_then(|picker| picker.as_ref())
        .expect("test picker");
    let mut cache = crate::ImageStateCache::new();
    let accounted = crate::IMAGE_STATE_MAX_SOURCE_BYTES / 2 + 1;
    for hash in 1..=2u64 {
        let protocol = picker.new_resize_protocol(image::DynamicImage::new_rgba8(1, 1));
        cache.insert(
            hash,
            crate::ImageState {
                protocol,
                source_path: std::path::PathBuf::from(format!("state-{hash}.png")),
                source_bytes: accounted,
                last_area: None,
                resize_mode: crate::ResizeMode::Fit,
                last_crop_top: false,
                last_viewport: None,
            },
        );
    }
    assert!(cache.total_source_bytes <= crate::IMAGE_STATE_MAX_SOURCE_BYTES);
    assert_eq!(cache.entries.len(), 1, "oldest protocol state should evict");
    assert!(cache.entries.contains_key(&2));
}

#[test]
fn png_dimension_probe_needs_only_the_header() {
    let path = std::env::temp_dir().join(format!(
        "jcode-png-header-{}-{}.png",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let mut header = [0u8; 24];
    header[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    header[16..20].copy_from_slice(&123u32.to_be_bytes());
    header[20..24].copy_from_slice(&456u32.to_be_bytes());
    std::fs::write(&path, header).expect("write header fixture");
    assert_eq!(
        crate::diagram_cache::get_png_dimensions(&path),
        Some((123, 456))
    );
    let _ = std::fs::remove_file(path);
}
