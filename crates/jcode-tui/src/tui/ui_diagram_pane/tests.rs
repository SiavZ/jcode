// Purpose: Check fit mode, centering and the choice between fitting and cropping.
// Invariants: Pass the font size in, so results do not depend on the terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diagram_pane/tests.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane/fit_plan.rs
// └── crates/jcode-tui/src/tui/ui_diagram_pane/sizing.rs
use super::{
    PinnedDiagramFitRenderPlan, diagram_view_uses_fit_mode, plan_pinned_diagram_fit_with_font,
    vcenter_fitted_image_with_font,
};
use ratatui::prelude::Rect;

#[test]
fn diagram_view_uses_fit_mode_when_unfocused_or_reset() {
    assert!(diagram_view_uses_fit_mode(false, 0, 0, 100));
    assert!(diagram_view_uses_fit_mode(true, 0, 0, 100));
    assert!(!diagram_view_uses_fit_mode(true, 1, 0, 100));
    assert!(!diagram_view_uses_fit_mode(true, 0, 1, 100));
    assert!(!diagram_view_uses_fit_mode(true, 0, 0, 90));
}

#[test]
fn vcenter_fitted_image_uses_the_full_inner_area_without_extra_padding() {
    let area = Rect::new(10, 5, 48, 38);
    let fitted = vcenter_fitted_image_with_font(area, 600, 300, Some((8, 16)));

    assert_eq!(fitted.x, area.x);
    assert_eq!(fitted.width, area.width);
    assert!(
        fitted.y > area.y,
        "wide image should be vertically centered"
    );
    assert!(fitted.y + fitted.height <= area.y + area.height);
}

#[test]
fn pinned_diagram_fit_plan_fills_pane_when_contain_would_be_tiny() {
    let inner = Rect::new(1, 1, 44, 49);
    let plan = plan_pinned_diagram_fit_with_font(inner, 614, 743, Some((15, 34)));

    match plan {
        PinnedDiagramFitRenderPlan::FillViewport {
            zoom_percent,
            scroll_x,
            scroll_y,
        } => {
            assert!(
                zoom_percent > 200,
                "auto fit-fill should not be capped at 200%, got {zoom_percent}%"
            );
            assert!(
                scroll_x > 0,
                "fill viewport should start horizontally centered"
            );
            assert_eq!(
                scroll_y, 0,
                "the full diagram height fits at the selected zoom in this pane"
            );
            assert_eq!(plan.visible_rect(inner), inner);
            assert_eq!(plan.mode_label(), format!("fit-fill@{zoom_percent}%"));
        }
        other => panic!("expected fill viewport for underutilized contain fit, got {other:?}"),
    }
}

#[test]
fn pinned_diagram_fit_plan_fills_wide_short_lr_flowchart() {
    // Regression for a side-pane Mermaid LR flowchart that rendered as a
    // tiny horizontal strip with large blank space below it. A 200% cap is
    // still too low here; matching the pane aspect requires a much higher
    // centered viewport zoom.
    let inner = Rect::new(75, 1, 118, 70);
    let plan = plan_pinned_diagram_fit_with_font(inner, 1440, 110, Some((8, 16)));

    match plan {
        PinnedDiagramFitRenderPlan::FillViewport {
            zoom_percent,
            scroll_x,
            scroll_y,
        } => {
            assert!(
                zoom_percent >= 700,
                "wide short diagrams need high fit-fill zoom, got {zoom_percent}%"
            );
            assert!(scroll_x > 0, "wide diagram should be horizontally centered");
            assert_eq!(scroll_y, 0, "short diagram should use its full height");
            assert_eq!(plan.visible_rect(inner), inner);
            assert_eq!(plan.mode_label(), format!("fit-fill@{zoom_percent}%"));
        }
        other => panic!("expected fit-fill viewport for wide short diagram, got {other:?}"),
    }
}

#[test]
fn pinned_diagram_fit_plan_keeps_contain_when_diagram_already_fills_pane() {
    let inner = Rect::new(0, 0, 36, 30);
    let plan = plan_pinned_diagram_fit_with_font(inner, 219, 360, Some((8, 16)));

    match plan {
        PinnedDiagramFitRenderPlan::Contain { area } => {
            assert_eq!(area.width, inner.width);
            assert_eq!(area.height, inner.height);
            assert_eq!(plan.visible_rect(inner), inner);
            assert_eq!(plan.mode_label(), "fit");
        }
        other => panic!("expected contain fit for well-utilized diagram, got {other:?}"),
    }
}

#[test]
fn pinned_diagram_fit_plan_keeps_contain_for_full_height_beetle_repro() {
    // Repro from a live Beetle/Harbor TUI frame: a simple TD flowchart
    // rendered as 1180x1470 in a 73x46-cell side pane. Contain uses almost
    // the whole pane, so auto fit must show the complete diagram. The old
    // readability-floor rule forced fit-fill@70%, cropping the top node
    // while leaving visible blank space below the chart.
    let inner = Rect::new(96, 1, 73, 46);
    let plan = plan_pinned_diagram_fit_with_font(inner, 1180, 1470, Some((8, 16)));

    match plan {
        PinnedDiagramFitRenderPlan::Contain { area } => {
            assert_eq!(area.width, 73);
            assert_eq!(area.height, 46);
            assert_eq!(area.y, inner.y);
            assert_eq!(plan.mode_label(), "fit");
        }
        other => panic!("expected full contain fit for Beetle repro, got {other:?}"),
    }
}
