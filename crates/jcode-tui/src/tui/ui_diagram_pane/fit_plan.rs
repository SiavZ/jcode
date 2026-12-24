// Purpose: Choose between the whole diagram and a readable centered crop.
// Invariants: Crop only if the whole diagram would leave much of the pane empty.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diagram_pane/fit_plan.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── crates/jcode-tui/src/tui/ui_diagram_pane/sizing.rs
use super::sizing::{div_ceil_u32, vcenter_fitted_image_with_font};
use ratatui::prelude::*;

const PINNED_DIAGRAM_TARGET_UTILIZATION_PERCENT: f64 = 85.0;
const PINNED_DIAGRAM_MIN_READABLE_ZOOM_PERCENT: u16 = 70;
const PINNED_DIAGRAM_MAX_AUTO_FILL_ZOOM_PERCENT: u16 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PinnedDiagramFitRenderPlan {
    /// Show the whole diagram, centered inside the pane.
    Contain { area: Rect },
    /// Keep text readable by filling the pane and cropping to a centered viewport.
    FillViewport {
        zoom_percent: u16,
        scroll_x: i32,
        scroll_y: i32,
    },
}

impl PinnedDiagramFitRenderPlan {
    pub(super) fn visible_rect(self, inner: Rect) -> Rect {
        match self {
            Self::Contain { area } => area,
            Self::FillViewport { .. } => inner,
        }
    }

    pub(super) fn mode_label(self) -> String {
        match self {
            Self::Contain { .. } => "fit".to_string(),
            Self::FillViewport { zoom_percent, .. } => format!("fit-fill@{zoom_percent}%"),
        }
    }
}

pub(super) fn utilization_percent(used: u32, total: u32) -> f64 {
    if total == 0 {
        0.0
    } else {
        (used as f64 * 100.0) / total as f64
    }
}

fn axis_fill_zoom_percent(available_cells: u16, image_px: u32, cell_px: u16) -> u16 {
    if available_cells == 0 || image_px == 0 || cell_px == 0 {
        return 100;
    }

    (available_cells as u32)
        .saturating_mul(cell_px as u32)
        .saturating_mul(100)
        .checked_div(image_px.max(1))
        .unwrap_or(100)
        .clamp(1, PINNED_DIAGRAM_MAX_AUTO_FILL_ZOOM_PERCENT as u32) as u16
}

fn fit_zoom_percent_for_area(
    area: Rect,
    img_w_px: u32,
    img_h_px: u32,
    font_size: Option<(u16, u16)>,
) -> u16 {
    if area.width == 0 || area.height == 0 || img_w_px == 0 || img_h_px == 0 {
        return 100;
    }

    let Some((font_w, font_h)) = font_size else {
        return 100;
    };
    let font_w = font_w.max(1) as u32;
    let font_h = font_h.max(1) as u32;
    let zoom_w = (area.width as u32)
        .saturating_mul(font_w)
        .saturating_mul(100)
        / img_w_px.max(1);
    let zoom_h = (area.height as u32)
        .saturating_mul(font_h)
        .saturating_mul(100)
        / img_h_px.max(1);
    zoom_w
        .min(zoom_h)
        .clamp(1, PINNED_DIAGRAM_MAX_AUTO_FILL_ZOOM_PERCENT as u32) as u16
}

fn centered_viewport_scroll_cells(
    image_px: u32,
    area_cells: u16,
    zoom_percent: u16,
    cell_px: u16,
) -> i32 {
    if image_px == 0 || area_cells == 0 || zoom_percent == 0 || cell_px == 0 {
        return 0;
    }

    let zoom = zoom_percent as u32;
    let view_px = (area_cells as u32)
        .saturating_mul(cell_px as u32)
        .saturating_mul(100)
        / zoom;
    let max_scroll_px = image_px.saturating_sub(view_px);
    if max_scroll_px == 0 {
        return 0;
    }

    let cell_px_at_zoom = div_ceil_u32((cell_px as u32).saturating_mul(100), zoom).max(1);

    ((max_scroll_px / 2) / cell_px_at_zoom).min(i32::MAX as u32) as i32
}

pub(super) fn plan_pinned_diagram_fit_with_font(
    area: Rect,
    img_w_px: u32,
    img_h_px: u32,
    font_size: Option<(u16, u16)>,
) -> PinnedDiagramFitRenderPlan {
    let contain_area = vcenter_fitted_image_with_font(area, img_w_px, img_h_px, font_size);
    if area.width == 0 || area.height == 0 || img_w_px == 0 || img_h_px == 0 {
        return PinnedDiagramFitRenderPlan::Contain { area: contain_area };
    }

    let Some((font_w, font_h)) = font_size else {
        return PinnedDiagramFitRenderPlan::Contain { area: contain_area };
    };
    let font_w = font_w.max(1);
    let font_h = font_h.max(1);
    let fit_zoom = fit_zoom_percent_for_area(area, img_w_px, img_h_px, Some((font_w, font_h)));
    let width_fill_zoom = axis_fill_zoom_percent(area.width, img_w_px, font_w);
    let height_fill_zoom = axis_fill_zoom_percent(area.height, img_h_px, font_h);
    let preferred_fill_zoom = width_fill_zoom.max(height_fill_zoom).clamp(
        PINNED_DIAGRAM_MIN_READABLE_ZOOM_PERCENT,
        PINNED_DIAGRAM_MAX_AUTO_FILL_ZOOM_PERCENT,
    );

    let width_utilization = utilization_percent(contain_area.width as u32, area.width as u32);
    let height_utilization = utilization_percent(contain_area.height as u32, area.height as u32);
    let contain_area_cells = (contain_area.width as u32).saturating_mul(contain_area.height as u32);
    let available_area_cells = (area.width as u32).saturating_mul(area.height as u32);
    let area_utilization = utilization_percent(contain_area_cells, available_area_cells);
    let underutilized = width_utilization < PINNED_DIAGRAM_TARGET_UTILIZATION_PERCENT
        || height_utilization < PINNED_DIAGRAM_TARGET_UTILIZATION_PERCENT
        || area_utilization < PINNED_DIAGRAM_TARGET_UTILIZATION_PERCENT;
    let meaningfully_larger = preferred_fill_zoom > fit_zoom.saturating_add(5);

    if underutilized && meaningfully_larger {
        return PinnedDiagramFitRenderPlan::FillViewport {
            zoom_percent: preferred_fill_zoom,
            scroll_x: centered_viewport_scroll_cells(
                img_w_px,
                area.width,
                preferred_fill_zoom,
                font_w,
            ),
            scroll_y: centered_viewport_scroll_cells(
                img_h_px,
                area.height,
                preferred_fill_zoom,
                font_h,
            ),
        };
    }

    PinnedDiagramFitRenderPlan::Contain { area: contain_area }
}

pub(super) fn plan_pinned_diagram_fit(
    area: Rect,
    img_w_px: u32,
    img_h_px: u32,
) -> PinnedDiagramFitRenderPlan {
    plan_pinned_diagram_fit_with_font(
        area,
        img_w_px,
        img_h_px,
        super::super::super::mermaid::get_font_size(),
    )
}
