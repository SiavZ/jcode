// Purpose: Check pinned diagram pane width and height estimates and the side panel layout they lead to.
// Invariants: Pane size respects the minimum width and the ratio cap for every tested image shape and font.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/diagrams/pane_sizing.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams/fitted_image.rs
// └── external: ratatui [test]
#[test]
fn test_estimate_pinned_diagram_pane_width_wide_image() {
    // A very wide image should get a wider pane
    let diagram = info_widget::DiagramInfo {
        hash: 10,
        width: 1600,
        height: 200,
        label: None,
    };
    let width = estimate_pinned_diagram_pane_width_with_font(&diagram, 30, 24, Some((8, 16)));
    assert!(
        width >= 24,
        "should be at least minimum width: got {}",
        width
    );
}

#[test]
fn test_estimate_pinned_diagram_pane_width_tall_image() {
    // A tall image should get a narrower pane (height-constrained)
    let diagram = info_widget::DiagramInfo {
        hash: 11,
        width: 200,
        height: 1600,
        label: None,
    };
    let width = estimate_pinned_diagram_pane_width_with_font(&diagram, 30, 24, Some((8, 16)));
    // Height-constrained: 30 rows - 2 border = 28 inner rows
    // image_w_cells = ceil(200/8) = 25
    // image_h_cells = ceil(1600/16) = 100
    // fit_w_cells = ceil(25*28/100) = 7
    // pane_width = 7 + 2 = 9, but clamped to min 24
    assert_eq!(width, 24, "tall image should be clamped to minimum width");
}

#[test]
fn test_estimate_pinned_diagram_pane_width_zero_font_size() {
    // With None font size, should use default (8, 16)
    let diagram = info_widget::DiagramInfo {
        hash: 12,
        width: 800,
        height: 600,
        label: None,
    };
    let with_font = estimate_pinned_diagram_pane_width_with_font(&diagram, 20, 24, Some((8, 16)));
    let with_default = estimate_pinned_diagram_pane_width_with_font(&diagram, 20, 24, None);
    assert_eq!(with_font, with_default);
}

#[test]
fn test_estimate_pinned_diagram_pane_height_wide_image() {
    // Wide image (1600x200) in a pane 80 cols wide.
    // Should need less height since the image is short.
    let diagram = info_widget::DiagramInfo {
        hash: 13,
        width: 1600,
        height: 200,
        label: None,
    };
    let height = estimate_pinned_diagram_pane_height(&diagram, 80, 6);
    assert!(
        height >= 6,
        "should be at least minimum height: got {}",
        height
    );
}

#[test]
fn test_estimate_pinned_diagram_pane_height_tall_image() {
    // Tall image (200x1600) in a pane 80 cols wide.
    // Width-constrained, so height depends on the width scaling.
    let diagram = info_widget::DiagramInfo {
        hash: 14,
        width: 200,
        height: 1600,
        label: None,
    };
    let height = estimate_pinned_diagram_pane_height(&diagram, 80, 6);
    assert!(
        height > 6,
        "tall image should need more than minimum height: got {}",
        height
    );
}

#[test]
fn test_side_panel_layout_ratio_capping() {
    // Test that diagram_width respects the auto-width cap.
    // area = 120 cols, cap = 75% -> cap = 90
    // If estimated pane width exceeds 90, it should be capped at 90.
    let diagram = info_widget::DiagramInfo {
        hash: 20,
        width: 2000,
        height: 400,
        label: None,
    };
    let area_width: u16 = 120;
    let auto_cap_percent: u32 = 75;
    let ratio_cap = ((area_width as u32 * auto_cap_percent) / 100) as u16;
    let min_diagram_width: u16 = 24;
    let min_chat_width: u16 = 20;
    let max_diagram = area_width.saturating_sub(min_chat_width);

    let needed = estimate_pinned_diagram_pane_width_with_font(
        &diagram,
        40,
        min_diagram_width,
        Some((8, 16)),
    );
    let diagram_width = needed
        .min(ratio_cap)
        .max(min_diagram_width)
        .min(max_diagram);

    assert!(
        diagram_width <= ratio_cap,
        "diagram_width ({}) should be <= ratio_cap ({})",
        diagram_width,
        ratio_cap
    );
    assert!(
        diagram_width >= min_diagram_width,
        "diagram_width ({}) should be >= min ({})",
        diagram_width,
        min_diagram_width
    );
    let chat_width = area_width.saturating_sub(diagram_width);
    assert!(
        chat_width >= min_chat_width,
        "chat_width ({}) should be >= min ({})",
        chat_width,
        min_chat_width
    );
}

#[test]
fn test_side_panel_layout_narrow_terminal() {
    // On a very narrow terminal (50 cols), side panel should still work
    // or gracefully degrade.
    let area_width: u16 = 50;
    let min_diagram_width: u16 = 24;
    let min_chat_width: u16 = 20;
    let max_diagram = area_width.saturating_sub(min_chat_width); // 30

    let diagram = info_widget::DiagramInfo {
        hash: 21,
        width: 600,
        height: 300,
        label: None,
    };
    let needed = estimate_pinned_diagram_pane_width_with_font(
        &diagram,
        30,
        min_diagram_width,
        Some((8, 16)),
    );
    let ratio_cap = ((area_width as u32 * 50) / 100) as u16; // 25
    let diagram_width = needed
        .min(ratio_cap)
        .max(min_diagram_width)
        .min(max_diagram);
    let chat_width = area_width.saturating_sub(diagram_width);

    assert!(
        diagram_width >= min_diagram_width,
        "narrow term: diagram_width ({}) >= min ({})",
        diagram_width,
        min_diagram_width
    );
    assert!(
        chat_width >= min_chat_width,
        "narrow term: chat_width ({}) >= min ({})",
        chat_width,
        min_chat_width
    );
    assert_eq!(
        diagram_width + chat_width,
        area_width,
        "widths should sum to total"
    );
}

#[test]
fn test_side_panel_image_width_utilization() {
    // This is the key test for the "only uses half width" bug.
    // After computing the pane width and getting the inner area (minus
    // 2 for borders), vcenter_fitted_image should return a rect where
    // the image width is close to the inner width for typical diagrams.
    let diagram = info_widget::DiagramInfo {
        hash: 30,
        width: 800,
        height: 400,
        label: None,
    };
    let area_width: u16 = 120;
    let area_height: u16 = 40;
    let min_diagram_width: u16 = 24;
    let ratio_cap = ((area_width as u32 * 50) / 100) as u16;
    let max_diagram = area_width.saturating_sub(20);

    let needed = estimate_pinned_diagram_pane_width_with_font(
        &diagram,
        area_height,
        min_diagram_width,
        Some((8, 16)),
    );
    let diagram_width = needed
        .min(ratio_cap)
        .max(min_diagram_width)
        .min(max_diagram);

    // Inner area after borders (1 cell each side)
    let inner = Rect {
        x: area_width.saturating_sub(diagram_width) + 1,
        y: 1,
        width: diagram_width.saturating_sub(2),
        height: area_height.saturating_sub(2),
    };

    let render_area =
        vcenter_fitted_image_with_font(inner, diagram.width, diagram.height, TEST_FONT);

    let utilization = render_area.width as f64 / inner.width as f64;
    assert!(
        utilization > 0.5,
        "image should use >50% of inner pane width: {}% ({}/{}) \
             pane_width={}, inner_width={}, render_width={}, \
             img={}x{}, needed={}",
        (utilization * 100.0) as u32,
        render_area.width,
        inner.width,
        diagram_width,
        inner.width,
        render_area.width,
        diagram.width,
        diagram.height,
        needed,
    );
}

#[test]
fn test_side_panel_image_width_various_aspect_ratios() {
    // Test various diagram aspect ratios to ensure none uses "only half"
    let test_cases: Vec<(u32, u32, &str)> = vec![
        (800, 400, "2:1 landscape"),
        (800, 600, "4:3 landscape"),
        (800, 800, "1:1 square"),
        (600, 400, "3:2 landscape"),
        (1200, 300, "4:1 wide panoramic"),
        (400, 600, "2:3 portrait"),
        (300, 900, "1:3 tall portrait"),
    ];

    for (img_w, img_h, label) in test_cases {
        let _diagram = info_widget::DiagramInfo {
            hash: img_w as u64 * 1000 + img_h as u64,
            width: img_w,
            height: img_h,
            label: None,
        };

        let pane_width: u16 = 50;
        let pane_height: u16 = 40;
        let inner = Rect {
            x: 71,
            y: 1,
            width: pane_width - 2,
            height: pane_height - 2,
        };

        let render_area = vcenter_fitted_image_with_font(inner, img_w, img_h, TEST_FONT);

        // For any diagram, at least one dimension should be well-utilized
        let w_util = render_area.width as f64 / inner.width as f64;
        let h_util = render_area.height as f64 / inner.height as f64;
        let max_util = w_util.max(h_util);

        assert!(
            max_util > 0.5,
            "{}: at least one dimension should be >50% utilized: \
                 w_util={:.0}% h_util={:.0}%, render={}x{}, inner={}x{}",
            label,
            w_util * 100.0,
            h_util * 100.0,
            render_area.width,
            render_area.height,
            inner.width,
            inner.height,
        );
    }
}

#[test]
fn test_estimate_pinned_diagram_pane_width_various_fonts() {
    // Different font sizes affect the computed pane width.
    // With a proportionally larger font, the raw image-in-cells count
    // is smaller, but ceiling arithmetic can add a cell back.
    let diagram = info_widget::DiagramInfo {
        hash: 50,
        width: 800,
        height: 600,
        label: None,
    };
    let w_8x16 = estimate_pinned_diagram_pane_width_with_font(&diagram, 30, 24, Some((8, 16)));
    let w_10x20 = estimate_pinned_diagram_pane_width_with_font(&diagram, 30, 24, Some((10, 20)));
    let w_16x32 = estimate_pinned_diagram_pane_width_with_font(&diagram, 30, 24, Some((16, 32)));
    // With a substantially larger font, we should need noticeably fewer cells
    assert!(
        w_16x32 <= w_8x16,
        "much larger font should need fewer or equal cells: 16x32={}, 8x16={}",
        w_16x32,
        w_8x16
    );
    // All should respect the minimum
    assert!(w_8x16 >= 24);
    assert!(w_10x20 >= 24);
    assert!(w_16x32 >= 24);
}

#[test]
fn test_side_panel_full_pipeline_width_check() {
    // End-to-end: simulate the entire side panel width calculation pipeline
    // and verify the image render area is reasonable.
    //
    // This mimics what draw_inner + draw_pinned_diagram do:
    // 1. estimate_pinned_diagram_pane_width -> pane width
    // 2. Rect with that width -> block.inner -> inner
    // 3. vcenter_fitted_image(inner, img_w, img_h) -> render_area
    // 4. render_image_widget_scale(render_area) -> image displayed

    let terminal_width: u16 = 120;
    let terminal_height: u16 = 40;
    let diagram = info_widget::DiagramInfo {
        hash: 60,
        width: 700,
        height: 350,
        label: None,
    };
    let font = Some((8u16, 16u16));

    // Step 1: compute pane width (mimics Side branch in draw_inner)
    let min_diagram_width: u16 = 24;
    let min_chat_width: u16 = 20;
    let max_diagram = terminal_width.saturating_sub(min_chat_width);
    let ratio: u32 = 50;
    let ratio_cap = ((terminal_width as u32 * ratio) / 100) as u16;
    let needed = estimate_pinned_diagram_pane_width_with_font(
        &diagram,
        terminal_height,
        min_diagram_width,
        font,
    );
    let pane_width = needed
        .min(ratio_cap)
        .max(min_diagram_width)
        .min(max_diagram);
    let chat_width = terminal_width.saturating_sub(pane_width);

    assert!(pane_width > 0 && chat_width > 0, "both areas must exist");

    // Step 2: compute inner area (Block::inner subtracts 1 from each side)
    let inner = Rect {
        x: chat_width + 1,
        y: 1,
        width: pane_width.saturating_sub(2),
        height: terminal_height.saturating_sub(2),
    };

    // Step 3: compute render area
    let render_area = vcenter_fitted_image_with_font(inner, diagram.width, diagram.height, font);

    // Step 4: verify the render area is reasonable
    assert!(
        render_area.width > 0 && render_area.height > 0,
        "render area should be non-empty"
    );
    assert!(
        render_area.x >= inner.x,
        "render area should be within inner"
    );
    assert!(
        render_area.x + render_area.width <= inner.x + inner.width,
        "render area should not exceed inner"
    );

    // THE KEY ASSERTION: the rendered image should use a significant
    // portion of the pane width, not just half.
    let pane_utilization = render_area.width as f64 / inner.width as f64;
    assert!(
        pane_utilization > 0.5,
        "CRITICAL: Image uses only {:.0}% of side panel width ({}/{})! \
             This is the 'half width' bug. Pipeline: terminal={}x{}, \
             pane_width={}, inner={}x{}, render={}x{}, img={}x{}",
        pane_utilization * 100.0,
        render_area.width,
        inner.width,
        terminal_width,
        terminal_height,
        pane_width,
        inner.width,
        inner.height,
        render_area.width,
        render_area.height,
        diagram.width,
        diagram.height,
    );
}
