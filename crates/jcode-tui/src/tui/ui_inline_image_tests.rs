// Purpose: Check image geometry, expand levels, labels and section rows.
// Invariants: Share the sample image item with the anchor and payload tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_image_tests.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests/anchors.rs
// └── crates/jcode-tui/src/tui/ui_inline_image_tests/payload_pipeline.rs
#[path = "ui_inline_image_tests/anchors.rs"]
mod anchors_tests;
#[path = "ui_inline_image_tests/payload_pipeline.rs"]
mod payload_pipeline_tests;

use super::*;

fn item(width: u32, height: u32) -> InlineImageItem {
    InlineImageItem {
        id: 0xABCD,
        width,
        height,
        label: "test.png".to_string(),
        uses_text_fallback: false,
        collapsed_by_default: false,
    }
}

#[test]
fn tool_images_start_as_clickable_labels_and_expand_on_demand() {
    struct Large;
    impl ImageExpandLevels for Large {
        fn expand_level(&self, _: u64) -> ImageExpandLevel {
            ImageExpandLevel::Large
        }
    }
    let mut image = item(600, 400);
    image.collapsed_by_default = true;
    let collapsed = anchored_image_lines(&[image.clone()], 80, true, &AllFit);
    assert_eq!(collapsed.len(), 3);
    assert!(jcode_tui_render::line_plain_text(&collapsed[1]).contains("click to show image"));
    assert_eq!(
        mermaid::parse_inline_image_placeholder(&collapsed[2]),
        Some((image.id, 0, 0))
    );
    let expanded = anchored_image_lines(&[image.clone()], 80, true, &Large);
    assert!(expanded.len() > collapsed.len());
    assert!(
        mermaid::parse_inline_image_placeholder(&expanded[2])
            .unwrap()
            .1
            > 0
    );
    let section = build_section(&[image], 80, 40, false, true, &AllFit);
    assert_eq!(section.image_regions[0].height, 0);
    assert_eq!(section.wrapped_lines.len(), 2);
    let user_image = anchored_image_lines(&[item(600, 400)], 80, true, &AllFit);
    assert!(
        user_image.len() > collapsed.len(),
        "user attachments remain expanded"
    );
}

#[test]
fn fit_rows_caps_tall_image_to_viewport_fraction() {
    // A very tall image must be capped so it cannot bury the transcript.
    let rows = fit_rows(100, 100_000, 80, 40);
    let cap = ((40u32 * MAX_VIEWPORT_FRACTION_PERCENT as u32) / 100) as u16;
    assert!(rows <= cap, "rows {rows} should be <= cap {cap}");
    assert!(rows >= MIN_IMAGE_ROWS);
}

#[test]
fn fit_rows_never_below_minimum() {
    let rows = fit_rows(10, 10, 80, 40);
    assert!(rows >= MIN_IMAGE_ROWS);
}

#[test]
fn fit_geometry_height_bound_image_narrows_proportionally() {
    // Tall image hits the viewport cap; the recorded cols must shrink with
    // it so the border/label hug the actual rendered picture.
    let (rows, cols) = fit_geometry(1000, 4000, 100, 40);
    let cap = ((40u32 * MAX_VIEWPORT_FRACTION_PERCENT as u32) / 100) as u16;
    assert!(rows <= cap);
    // Width-bound it would be ~100 cols; height-bound it must be far less.
    assert!(cols < 50, "height-bound image should be narrow, got {cols}");
    assert!(cols > 2, "image must occupy some columns, got {cols}");
}

#[test]
fn fit_geometry_small_window_never_exceeds_chat_width() {
    for chat_width in [1u16, 2, 3, 5, 10] {
        for viewport_height in [1u16, 2, 5, 10] {
            let (rows, cols) = fit_geometry(1920, 1080, chat_width, viewport_height);
            assert!(
                cols <= chat_width.max(2),
                "cols {cols} > width {chat_width}"
            );
            assert!(rows >= MIN_IMAGE_ROWS);
        }
    }
}

#[test]
fn fit_geometry_zero_dims_safe() {
    let (rows, cols) = fit_geometry(0, 0, 80, 40);
    assert!(rows >= MIN_IMAGE_ROWS);
    assert!(cols <= 80);
}

#[test]
fn build_section_records_region_width() {
    let items = vec![item(600, 400)];
    let section = build_section(&items, 80, 40, false, true, &AllFit);
    let region = &section.image_regions[0];
    assert!(
        region.width > 2,
        "region width should include the image, got {}",
        region.width
    );
    assert!(region.width <= 80);
}

#[test]
fn build_section_emits_one_fit_region_per_image_with_label() {
    let items = vec![item(600, 400), item(800, 600)];
    let section = build_section(&items, 80, 40, true, true, &AllFit);
    assert_eq!(section.image_regions.len(), 2);
    for region in &section.image_regions {
        assert_eq!(region.render, ImageRegionRender::Fit);
        assert_eq!(region.hash, 0xABCD);
        // The region must point at blank placeholder lines, never the label.
        let first = &section.wrapped_lines[region.abs_line_idx];
        assert!(
            jcode_tui_render::line_plain_text(first).trim().is_empty(),
            "region should start on a blank placeholder line"
        );
        // Region height must match its line span.
        assert_eq!(
            region.end_line - region.abs_line_idx,
            region.height as usize
        );
    }
    // A dim label line precedes the first region.
    let label_line = jcode_tui_render::line_plain_text(&section.wrapped_lines[1]);
    assert!(
        label_line.contains("test.png"),
        "label missing: {label_line:?}"
    );
}

#[test]
fn build_section_is_empty_for_no_items() {
    let section = build_section(&[], 80, 40, false, true, &AllFit);
    assert!(section.wrapped_lines.is_empty());
    assert!(section.image_regions.is_empty());
}

#[test]
fn build_section_hidden_collapses_to_label_stub_with_show_badge() {
    let items = vec![item(600, 400)];
    let section = build_section(&items, 80, 40, false, false, &AllFit);
    assert!(
        section.image_regions.is_empty(),
        "hidden images must not emit drawable regions"
    );
    let text: String = section
        .wrapped_lines
        .iter()
        .map(jcode_tui_render::line_plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("test.png"), "label should remain: {text:?}");
    assert!(
        text.contains("show image"),
        "show badge should render: {text:?}"
    );
}

#[test]
fn visible_label_line_advertises_hide_badge() {
    let line = image_label_line(&item(600, 400), 80, true, ImageExpandLevel::Fit);
    let text = jcode_tui_render::line_plain_text(&line);
    assert!(text.contains("⇧I]"), "badge keys missing: {text:?}");
    assert!(text.contains("hide"), "hide hint missing: {text:?}");
}

#[test]
fn fallback_image_has_an_attached_terminal_capability_note() {
    let mut fallback = item(600, 400);
    fallback.uses_text_fallback = true;
    let section = build_section(&[fallback], 80, 40, false, true, &AllFit);
    let text = section
        .wrapped_lines
        .iter()
        .map(jcode_tui_render::line_plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains(mermaid::TERMINAL_IMAGE_FALLBACK_NOTE));
    let region = section.image_regions[0];
    assert_eq!(region.abs_line_idx, 1);
    assert!(
        section.wrapped_lines[region.end_line..]
            .iter()
            .map(jcode_tui_render::line_plain_text)
            .any(|line| line.contains(mermaid::TERMINAL_IMAGE_FALLBACK_NOTE)),
        "fallback note should be attached immediately after the image body"
    );
}

#[test]
fn native_image_render_does_not_show_the_fallback_note() {
    let section = build_section(&[item(600, 400)], 80, 40, false, true, &AllFit);
    let text = section
        .wrapped_lines
        .iter()
        .map(jcode_tui_render::line_plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!text.contains(mermaid::TERMINAL_IMAGE_FALLBACK_NOTE));
    assert_eq!(section.image_regions[0].abs_line_idx, 1);
}

#[test]
fn generated_image_label_is_truncated_to_one_terminal_row() {
    let mut generated = item(1536, 864);
    generated.label = "/home/jeremy/jcode/.jcode/generated-images/1783707839145-ig_0c5e377de871aba5016a51388779588196944d98eff2c7aa30.png".to_string();

    let line = image_label_line(&generated, 52, true, ImageExpandLevel::Fit);
    let text = jcode_tui_render::line_plain_text(&line);

    assert!(line.width() <= 52, "label exceeded chat width: {text:?}");
    assert!(
        text.contains('…'),
        "truncated label needs an ellipsis: {text:?}"
    );
    assert!(
        text.ends_with("hide"),
        "toggle suffix must remain visible: {text:?}"
    );
    assert!(
        !text.contains('\n'),
        "label must remain one logical line: {text:?}"
    );
}

#[test]
fn expand_level_cycle_visits_every_level_and_wraps() {
    assert_eq!(ImageExpandLevel::Fit.next(), ImageExpandLevel::Large);
    assert_eq!(ImageExpandLevel::Large.next(), ImageExpandLevel::Full);
    assert_eq!(ImageExpandLevel::Full.next(), ImageExpandLevel::Fit);
}

#[test]
fn expand_level_caps_grow_monotonically() {
    assert!(
        ImageExpandLevel::Fit.anchored_cap_rows() < ImageExpandLevel::Large.anchored_cap_rows()
    );
    assert!(
        ImageExpandLevel::Large.anchored_cap_rows() < ImageExpandLevel::Full.anchored_cap_rows()
    );
    // Full must stay under kitty's virtual-placement row limit (296) so
    // stable fit rendering keeps working at every level.
    assert!(ImageExpandLevel::Full.anchored_cap_rows() < 296);
}

#[test]
fn expanded_level_upscales_a_small_mermaid_render() {
    // Mermaid's content-hugging PNG can be much smaller than the available
    // transcript width. The old geometry refused to exceed native pixels,
    // so clicking changed the level and toast but not the displayed size.
    let fit = fit_geometry_anchored(100, 100, 80, ImageExpandLevel::Fit);
    let large = fit_geometry_anchored(100, 100, 80, ImageExpandLevel::Large);

    assert!(
        large.0 > fit.0 && large.1 > fit.1,
        "expanded geometry should visibly grow: fit={fit:?}, large={large:?}"
    );
}

#[test]
fn visible_label_line_stays_single_purpose_without_expand_badge() {
    // The label must stay a short single line: no expand badge, no dots.
    let line = image_label_line(&item(600, 400), 80, true, ImageExpandLevel::Fit);
    let text = jcode_tui_render::line_plain_text(&line);
    assert!(
        !text.contains("expand") && !text.contains('○') && !text.contains('●'),
        "label line must not carry an expand badge: {text:?}"
    );
}

#[test]
fn hidden_label_line_omits_expand_badge() {
    let line = image_label_line(&item(600, 400), 80, false, ImageExpandLevel::Fit);
    let text = jcode_tui_render::line_plain_text(&line);
    assert!(text.contains("show image"), "show badge missing: {text:?}");
    assert!(
        !text.contains("expand"),
        "hidden image must hide expand badge: {text:?}"
    );
}

#[test]
fn expanded_level_makes_anchored_image_taller() {
    let fit = fit_geometry_anchored(1000, 4000, 100, ImageExpandLevel::Fit).0;
    let large = fit_geometry_anchored(1000, 4000, 100, ImageExpandLevel::Large).0;
    let full = fit_geometry_anchored(1000, 4000, 100, ImageExpandLevel::Full).0;
    assert!(large > fit, "Large ({large}) should exceed Fit ({fit})");
    assert!(full > large, "Full ({full}) should exceed Large ({large})");
}

#[test]
fn anchored_image_lines_hidden_emit_no_placeholder_markers() {
    let items = vec![item(600, 400)];
    let lines = anchored_image_lines(&items, 80, false, &AllFit);
    assert!(
        lines
            .iter()
            .filter_map(mermaid::parse_inline_image_placeholder)
            .next()
            .is_none(),
        "hidden images must not emit geometry markers"
    );
    let text: String = lines
        .iter()
        .map(jcode_tui_render::line_plain_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("show image"), "show badge missing: {text:?}");
}

#[test]
fn anchored_geometry_is_viewport_independent() {
    // The anchored fit must not depend on any viewport height so the body
    // cache (keyed by width only) stays valid across resizes.
    let (rows, cols) = fit_geometry_anchored(1920, 1080, 100, ImageExpandLevel::Fit);
    assert!(rows >= MIN_IMAGE_ROWS);
    assert!(rows <= ANCHORED_MAX_ROWS);
    assert!(cols <= 100);
}
