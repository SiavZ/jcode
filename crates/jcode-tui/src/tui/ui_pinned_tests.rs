// Purpose: Exercise image sizing, panning, raster placement, clipping and Mermaid probes.
// Invariants: Tests serialize changes to Mermaid rendering state and restore video export mode after placeholder rendering.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned_tests.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_mermaid_debug.rs
// ├── external: image [test]
// ├── external: ratatui [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use std::sync::{Mutex, OnceLock};

fn clear_side_panel_render_caches() {
    super::clear_side_panel_render_caches();
}

fn mermaid_test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn with_mermaid_placeholder_mode<T>(f: impl FnOnce() -> T) -> T {
    struct ResetVideoExportMode;
    impl Drop for ResetVideoExportMode {
        fn drop(&mut self) {
            crate::tui::mermaid::set_video_export_mode(false);
        }
    }

    let _guard = mermaid_test_lock()
        .lock()
        .expect("mermaid placeholder test lock");
    crate::tui::mermaid::set_video_export_mode(true);
    let _reset = ResetVideoExportMode;
    let result = f();
    result
}

fn with_serialized_mermaid_state<T>(f: impl FnOnce() -> T) -> T {
    let _guard = mermaid_test_lock().lock().expect("mermaid test lock");
    f()
}

fn sample_mermaid_page(content: impl Into<String>) -> crate::side_panel::SidePanelPage {
    use std::hash::{Hash as _, Hasher as _};

    let content = content.into();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    content.hash(&mut hasher);
    let content_hash = hasher.finish();

    crate::side_panel::SidePanelPage {
        id: format!("mermaid_demo_{content_hash:016x}"),
        title: format!("Mermaid Demo {content_hash:016x}"),
        file_path: format!("mermaid_demo_{content_hash:016x}.md"),
        format: crate::side_panel::SidePanelPageFormat::Markdown,
        pdf_data: None,
        source: crate::side_panel::SidePanelPageSource::Managed,
        content,
        updated_at_ms: content_hash,
    }
}

#[test]
fn side_panel_mermaid_measurement_reserves_scrollbar_in_render_profile() {
    let full = Rect::new(10, 5, 48, 30);
    let profiled = side_panel_mermaid_profile_area(full, true);

    assert_eq!(profiled, Rect::new(10, 5, 47, 30));
    assert_eq!(side_panel_mermaid_profile_area(full, false), full);
    assert_eq!(
        super::diagram_pane::content_area_preferred_aspect_ratio(profiled),
        super::diagram_pane::content_area_preferred_aspect_ratio(Rect::new(10, 5, 47, 30)),
    );
}

#[test]
fn clamp_side_panel_image_rows_leaves_room_for_following_content() {
    let rows = clamp_side_panel_image_rows(18, 16, 2, true);
    assert_eq!(rows, 15);
}

#[test]
fn clamp_side_panel_image_rows_preserves_estimate_without_following_content() {
    let rows = clamp_side_panel_image_rows(18, 16, 2, false);
    assert_eq!(rows, 16);
}

#[test]
fn clamp_side_panel_image_rows_keeps_minimum_image_presence() {
    let rows = clamp_side_panel_image_rows(10, 5, 1, true);
    assert_eq!(rows, 4);
}

#[test]
fn clamp_side_panel_image_rows_ignores_preceding_document_length() {
    let near_top = clamp_side_panel_image_rows(18, 16, 2, true);
    let far_down_page = clamp_side_panel_image_rows(18, 16, 200, true);
    assert_eq!(near_top, 15);
    assert_eq!(far_down_page, near_top);
}

#[test]
fn estimate_side_panel_image_rows_uses_actual_inner_width() {
    let rows = estimate_side_panel_image_rows_with_font(999, 1454, 36, Some((8, 16)));
    assert_eq!(rows, 27);
}

#[test]
fn side_panel_mermaid_switches_to_scrollable_viewport_when_fit_would_be_too_small() {
    let layout =
        estimate_side_panel_image_layout_with_font(4000, 2000, 24, 20, 0, false, Some((8, 16)));

    assert_eq!(
        layout.render_mode,
        SidePanelImageRenderMode::ScrollableViewport {
            zoom_percent: SIDE_PANEL_INLINE_IMAGE_MIN_ZOOM_PERCENT,
        }
    );
    assert!(layout.rows > 20, "expected tall scrollable diagram rows");
    assert!(layout.render_mode.is_scrollable());
}

#[test]
fn side_panel_mermaid_fit_fill_allows_wide_short_diagrams_above_200_percent() {
    // A left-to-right flowchart can be very wide and short. Capping automatic
    // fill at 200% leaves it as a thin strip with most of the pane blank.
    let layout =
        estimate_side_panel_image_layout_with_font(1440, 110, 118, 70, 0, false, Some((8, 16)));

    match layout.render_mode {
        SidePanelImageRenderMode::ScrollableViewport { zoom_percent } => {
            assert!(
                zoom_percent >= 700,
                "wide short side-panel diagrams need high fit-fill zoom, got {zoom_percent}%"
            );
        }
        other => panic!("expected scrollable viewport for wide short diagram, got {other:?}"),
    }
    assert!(
        layout.rows >= 70,
        "high fill zoom should reserve enough rows to fill the pane, got {}",
        layout.rows
    );
}

#[test]
fn side_panel_mermaid_keeps_fit_mode_when_zoom_stays_readable() {
    let layout =
        estimate_side_panel_image_layout_with_font(300, 480, 36, 30, 0, true, Some((8, 16)));

    assert_eq!(layout.render_mode, SidePanelImageRenderMode::Fit);
    assert_eq!(layout.rows, 29);
    assert!(!layout.render_mode.is_scrollable());
}

#[test]
fn side_panel_generated_image_marker_renders_as_image_placement() {
    let marker = crate::tui::mermaid::image_widget_placeholder_markdown(0x1234);
    let page = sample_mermaid_page(format!("# Generated image\n\n{marker}\nDetails below"));
    let rendered = render_side_panel_markdown_cached(&page, Rect::new(0, 0, 40, 20), true, false);

    assert_eq!(rendered.image_placements.len(), 1);
    assert_eq!(rendered.image_placements[0].hash, 0x1234);
}

#[test]
fn side_panel_markdown_image_path_renders_as_image_placement() {
    with_serialized_mermaid_state(|| {
        clear_side_panel_render_caches();
        let dir = std::env::temp_dir().join(format!(
            "jcode-side-panel-image-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp image dir");
        let path = dir.join("generated.png");
        ::image::RgbaImage::from_pixel(3, 2, ::image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .expect("write temp png");

        let page = sample_mermaid_page(format!(
            "# Generated image\n\n![Generated image]({})\n\nDetails below",
            path.display()
        ));
        let rendered =
            render_side_panel_markdown_cached(&page, Rect::new(0, 0, 40, 20), true, false);

        assert_eq!(rendered.image_placements.len(), 1);
        let placement = &rendered.image_placements[0];
        let (cached_path, width, height) = crate::tui::mermaid::get_cached_png(placement.hash)
            .expect("registered markdown image path");
        assert_eq!(cached_path, path);
        assert_eq!((width, height), (3, 2));

        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn side_panel_svg_graph_renders_as_raster_image_placement() {
    with_serialized_mermaid_state(|| {
        clear_side_panel_render_caches();
        let dir = tempfile::tempdir().expect("temporary graph directory");
        let path = dir.path().join("graph.SVG");
        std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect width="300" height="200" fill="#ff0000"/></svg>"##)
            .expect("write SVG graph");
        let mut page = sample_mermaid_page("![Power draw](graph.SVG)".to_string());
        page.file_path = dir.path().join("report.md").to_string_lossy().into_owned();
        let rendered =
            render_side_panel_markdown_cached(&page, Rect::new(0, 0, 40, 20), true, false);
        assert_eq!(rendered.image_placements.len(), 1);
        let (cached_path, width, height) =
            mermaid::get_cached_png(rendered.image_placements[0].hash).expect("rasterized graph");
        assert_eq!((width, height), (300, 200));
        assert_ne!(cached_path, path);
        let pixels = ::image::open(cached_path)
            .expect("decodable raster")
            .to_rgba8();
        assert_eq!(pixels.get_pixel(150, 100).0, [255, 0, 0, 255]);

        std::fs::write(&path, "not valid SVG").expect("replace with invalid SVG");
        assert!(mermaid::register_markdown_image(&path).is_none());
    });
}

#[test]
fn side_panel_image_zoom_uses_scrollable_viewport_layout() {
    with_serialized_mermaid_state(|| {
        clear_side_panel_render_caches();
        let dir = std::env::temp_dir().join(format!(
            "jcode-side-panel-image-zoom-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp image dir");
        let path = dir.join("generated.png");
        ::image::RgbaImage::from_pixel(80, 80, ::image::Rgba([0, 0, 255, 255]))
            .save(&path)
            .expect("write temp png");

        let page = sample_mermaid_page(format!(
            "# Generated image\n\n![Generated image]({})",
            path.display()
        ));
        let rendered = render_side_panel_markdown_cached_with_zoom(
            &page,
            Rect::new(0, 0, 40, 20),
            true,
            false,
            150,
        );

        assert_eq!(rendered.image_placements.len(), 1);
        assert_eq!(
            rendered.image_placements[0].render_mode,
            SidePanelImageRenderMode::ScrollableViewport { zoom_percent: 150 }
        );

        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn side_panel_mermaid_prefers_viewport_when_downscaled_fit_wastes_space() {
    let layout =
        estimate_side_panel_image_layout_with_font(226, 504, 36, 30, 0, false, Some((8, 16)));

    assert_eq!(
        layout.render_mode,
        SidePanelImageRenderMode::ScrollableViewport { zoom_percent: 127 }
    );
    assert_eq!(layout.rows, 41);
    assert!(layout.render_mode.is_scrollable());
}

#[test]
fn side_panel_mermaid_scales_up_to_fill_nearly_matching_pane() {
    let layout =
        estimate_side_panel_image_layout_with_font(219, 360, 36, 30, 0, false, Some((8, 16)));
    let fitted = fit_image_area_with_font(
        Rect::new(0, 0, 36, layout.rows),
        219,
        360,
        Some((8, 16)),
        true,
        false,
    );

    assert_eq!(layout.render_mode, SidePanelImageRenderMode::Fit);
    assert_eq!(layout.rows, 30);
    assert_eq!(fitted.width, 36);
    assert_eq!(fitted.height, 30);
}

#[test]
fn fit_side_panel_image_area_scales_up_small_image_to_use_available_width() {
    let area = Rect::new(0, 0, 36, 30);
    let fitted = fit_image_area_with_font(area, 160, 240, Some((8, 16)), true, false);

    assert_eq!(fitted.x, area.x);
    assert_eq!(fitted.width, area.width);
    assert_eq!(fitted.height, 27);
}

#[test]
fn side_panel_mermaid_probe_reports_full_utilization_for_nearly_matching_diagram() {
    // Serialized: the probe evicts shared render-cache state and performs a
    // real render, which races with the placeholder-mode rendering tests.
    let probe = with_serialized_mermaid_state(|| {
        debug_probe_side_panel_mermaid(
            "flowchart TD\n    A[Start] --> B[Process]\n    B --> C{Decision}\n    C -->|Yes| D[Ship]\n    C -->|No| E[Retry]\n    E --> B\n",
            36,
            30,
            Some((8, 16)),
            true,
        )
    })
    .expect("probe");

    // The rendered PNG geometry depends on the pinned mermaid renderer, so
    // assert the fit-policy invariants instead of exact renderer-derived
    // cell counts (exact-value coverage lives in the pure-geometry tests
    // above that feed pinned pixel dimensions).
    assert_eq!(probe.render_mode, "fit");
    assert!(
        probe.estimated_rows <= 30,
        "fit mode must not reserve more rows than the pane: {}",
        probe.estimated_rows
    );
    assert_eq!(probe.layout_fit.width_cells, 36);
    assert!(
        probe.layout_fit.area_utilization_percent >= 85.0,
        "nearly matching diagram should fill the pane: {:?}",
        probe.layout_fit
    );
    assert_eq!(probe.widget_fit.width_cells, probe.layout_fit.width_cells);
    assert_eq!(probe.widget_fit.height_cells, probe.layout_fit.height_cells);
}

#[test]
fn side_panel_mermaid_probe_reports_viewport_fill_for_underutilized_fit() {
    // Serialized: see side_panel_mermaid_probe_reports_full_utilization_for_nearly_matching_diagram.
    let probe = with_serialized_mermaid_state(|| {
        debug_probe_side_panel_mermaid(
            "flowchart TD\n    A[Start] --> B[Get Idea]\n    B --> C[Research Topic]\n    B --> D[Talk to Team]\n    B --> E[Look at Examples]\n    C --> F[Pick Best Option]\n    D --> F\n    E --> F\n    F --> G[Create Plan]\n    G --> H[Gather Tools]\n    G --> I[Set Timeline]\n    H --> J[Start Work]\n    I --> J\n    J --> K[Build First Draft]\n    J --> L[Test Progress]\n    K --> M[Review Results]\n    L --> M\n    M --> N{Good Enough?}\n    N -->|Yes| O[Finalize]\n    N -->|No| P[Make Changes]\n    P --> Q[Improve Draft]\n    Q --> R[Test Again]\n    R --> M\n    O --> S[Finish]\n",
            36,
            30,
            Some((8, 16)),
            true,
        )
    })
    .expect("probe");

    // Renderer-derived pixel dimensions drift across pinned mermaid renderer
    // versions, so assert the fill policy rather than an exact zoom percent.
    assert!(
        probe.render_mode.starts_with("scrollable-viewport@"),
        "underutilized fit should switch to a scrollable viewport: {}",
        probe.render_mode
    );
    assert!(
        probe.layout_fit.width_cells < 36,
        "tall diagram should not width-fill in fit mode: {:?}",
        probe.layout_fit
    );
    assert_eq!(probe.widget_fit.width_cells, 36);
    assert_eq!(probe.widget_fit.height_cells, 30);
    assert!(probe.widget_fit.area_utilization_percent > probe.layout_fit.area_utilization_percent);
}

#[test]
fn side_panel_viewport_scroll_x_applies_horizontal_pan_around_center() {
    let centered = side_panel_viewport_scroll_x(4000, 24, 70, true, Some((8, 16)), 0);
    let panned_right = side_panel_viewport_scroll_x(4000, 24, 70, true, Some((8, 16)), 6);
    let panned_left = side_panel_viewport_scroll_x(4000, 24, 70, true, Some((8, 16)), -6);

    assert!(centered > 0, "expected oversized diagram to start centered");
    assert!(
        panned_right > centered,
        "expected positive pan to move viewport right"
    );
    assert!(
        panned_left < centered,
        "expected negative pan to move viewport left"
    );
}

#[test]
fn side_panel_viewport_scroll_x_handles_high_auto_fill_zoom() {
    let centered = side_panel_viewport_scroll_x(1800, 52, 832, true, Some((10, 20)), 0);
    let left_aligned = side_panel_viewport_scroll_x(1800, 52, 832, false, Some((10, 20)), 0);

    assert!(
        centered > 0,
        "high fit-fill zoom should still compute a centered horizontal viewport"
    );
    assert_eq!(left_aligned, 0);
}

#[test]
fn fit_side_panel_image_area_centers_constrained_image_horizontally() {
    let area = Rect::new(10, 4, 36, 12);
    let fitted = fit_image_area_with_font(area, 999, 1454, Some((8, 16)), true, false);

    assert!(fitted.width < area.width);
    assert!(
        fitted.x > area.x,
        "expected horizontal centering: {:?} within {:?}",
        fitted,
        area
    );
    assert_eq!(
        fitted.y, area.y,
        "inline side-panel images should remain top-aligned"
    );
    assert_eq!(fitted.height, area.height);
}

#[test]
fn fit_side_panel_image_area_preserves_full_width_when_width_constrained() {
    let area = Rect::new(0, 0, 36, 30);
    let fitted = fit_image_area_with_font(area, 999, 1454, Some((8, 16)), true, false);

    assert_eq!(fitted.x, area.x);
    assert_eq!(fitted.width, area.width);
    assert!(fitted.height < area.height);
}

#[test]
fn plan_fit_image_render_uses_clipped_viewport_for_partial_visibility() {
    let viewport = Rect::new(0, 10, 36, 12);
    let plan = plan_fit_image_render(viewport, 4, 0, 12, 720, 1440, true).expect("fit render plan");

    match plan {
        FitImageRenderPlan::ClippedViewport {
            area,
            scroll_y,
            zoom_percent,
        } => {
            assert!(
                area.height < 12,
                "expected clipped visible height: {area:?}"
            );
            assert!(scroll_y > 0, "expected positive vertical clip offset");
            assert!(zoom_percent > 0);
        }
        other => panic!("expected clipped viewport plan, got {other:?}"),
    }
}

#[test]
fn plan_fit_image_render_uses_full_fit_when_fully_visible() {
    let viewport = Rect::new(0, 10, 36, 12);
    let plan = plan_fit_image_render(viewport, 0, 0, 12, 720, 1440, true).expect("fit render plan");

    match plan {
        FitImageRenderPlan::Full { area } => {
            assert_eq!(area.y, viewport.y);
            assert_eq!(area.height, viewport.height);
        }
        other => panic!("expected full fit plan, got {other:?}"),
    }
}

#[path = "ui_pinned/cache_tests.rs"]
mod cache_tests;
#[path = "ui_pinned/render_tests.rs"]
mod render_tests;
