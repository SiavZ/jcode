// Purpose: Record how the pinned diagram was drawn for debug commands and tests.
// Invariants: One snapshot exists per thread and is cleared when no diagram is drawn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_diagram_pane/debug_snapshot.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// └── crates/jcode-tui/src/tui/ui_diagram_pane/fit_plan.rs
use super::diagram_view_uses_fit_mode;
use super::fit_plan::{
    PinnedDiagramFitRenderPlan, plan_pinned_diagram_fit_with_font, utilization_percent,
};
use crate::tui::info_widget;
use ratatui::prelude::*;
use serde::Serialize;
use std::cell::RefCell;

#[derive(Debug, Clone, Default, Serialize)]
pub struct PinnedDiagramProbeRect {
    pub width_cells: u16,
    pub height_cells: u16,
    pub width_utilization_percent: f64,
    pub height_utilization_percent: f64,
    pub area_utilization_percent: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PinnedDiagramLiveDebugSnapshot {
    pub index: usize,
    pub total: usize,
    pub pane_width_cells: u16,
    pub pane_height_cells: u16,
    pub inner_width_cells: u16,
    pub inner_height_cells: u16,
    pub focused: bool,
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub zoom_percent: u8,
    pub render_mode: String,
    pub rendered_png_width_px: u32,
    pub rendered_png_height_px: u32,
    pub pane_utilization: PinnedDiagramProbeRect,
    pub inner_utilization: PinnedDiagramProbeRect,
    pub log: String,
}

#[derive(Default)]
pub(super) struct PinnedDiagramDebugState {
    pub(super) live_snapshot: Option<PinnedDiagramLiveDebugSnapshot>,
}

fn probe_rect(
    rendered_width: u16,
    rendered_height: u16,
    total_width: u16,
    total_height: u16,
) -> PinnedDiagramProbeRect {
    PinnedDiagramProbeRect {
        width_cells: rendered_width,
        height_cells: rendered_height,
        width_utilization_percent: utilization_percent(rendered_width as u32, total_width as u32),
        height_utilization_percent: utilization_percent(
            rendered_height as u32,
            total_height as u32,
        ),
        area_utilization_percent: utilization_percent(
            rendered_width as u32 * rendered_height as u32,
            total_width as u32 * total_height as u32,
        ),
    }
}

pub(super) fn pinned_diagram_render_mode_label(fit_mode: bool, zoom_percent: u8) -> String {
    if fit_mode {
        "fit".to_string()
    } else {
        format!("scrollable-viewport@{zoom_percent}%")
    }
}

#[derive(Clone, Copy)]
pub(super) struct PinnedDiagramSnapshotLayout {
    pub(super) area: Rect,
    pub(super) inner: Rect,
    pub(super) index: usize,
    pub(super) total: usize,
}

#[derive(Clone, Copy)]
pub(super) struct PinnedDiagramSnapshotView {
    pub(super) focused: bool,
    pub(super) scroll_x: i32,
    pub(super) scroll_y: i32,
    pub(super) zoom_percent: u8,
}

pub(super) fn build_pinned_diagram_live_snapshot(
    diagram: &info_widget::DiagramInfo,
    layout: PinnedDiagramSnapshotLayout,
    view: PinnedDiagramSnapshotView,
) -> PinnedDiagramLiveDebugSnapshot {
    build_pinned_diagram_live_snapshot_with_font(
        diagram,
        layout,
        view,
        super::super::super::mermaid::get_font_size(),
    )
}

fn build_pinned_diagram_live_snapshot_with_font(
    diagram: &info_widget::DiagramInfo,
    layout: PinnedDiagramSnapshotLayout,
    view: PinnedDiagramSnapshotView,
    font_size: Option<(u16, u16)>,
) -> PinnedDiagramLiveDebugSnapshot {
    let PinnedDiagramSnapshotLayout {
        area,
        inner,
        index,
        total,
    } = layout;
    let PinnedDiagramSnapshotView {
        focused,
        scroll_x,
        scroll_y,
        zoom_percent,
    } = view;
    let fit_mode = diagram_view_uses_fit_mode(focused, scroll_x, scroll_y, zoom_percent);
    let fit_plan = if fit_mode {
        Some(plan_pinned_diagram_fit_with_font(
            inner,
            diagram.width,
            diagram.height,
            font_size,
        ))
    } else {
        None
    };
    let visible_rect = fit_plan.map_or(inner, |plan| plan.visible_rect(inner));
    let pane_utilization = probe_rect(
        visible_rect.width,
        visible_rect.height,
        area.width,
        area.height,
    );
    let inner_utilization = probe_rect(
        visible_rect.width,
        visible_rect.height,
        inner.width,
        inner.height,
    );
    let render_mode = fit_plan.map_or_else(
        || pinned_diagram_render_mode_label(fit_mode, zoom_percent),
        PinnedDiagramFitRenderPlan::mode_label,
    );

    PinnedDiagramLiveDebugSnapshot {
        index,
        total,
        pane_width_cells: area.width,
        pane_height_cells: area.height,
        inner_width_cells: inner.width,
        inner_height_cells: inner.height,
        focused,
        scroll_x,
        scroll_y,
        zoom_percent,
        render_mode: render_mode.clone(),
        rendered_png_width_px: diagram.width,
        rendered_png_height_px: diagram.height,
        pane_utilization,
        inner_utilization: inner_utilization.clone(),
        log: format!(
            "diagram#{}/{} {} visible={}x{} cells ({:.1}% inner area)",
            index + 1,
            total.max(1),
            render_mode,
            inner_utilization.width_cells,
            inner_utilization.height_cells,
            inner_utilization.area_utilization_percent,
        ),
    }
}

pub fn debug_probe_pinned_diagram(
    diagram: &info_widget::DiagramInfo,
    area: Rect,
    inner: Rect,
    focused: bool,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u8,
) -> PinnedDiagramLiveDebugSnapshot {
    build_pinned_diagram_live_snapshot(
        diagram,
        PinnedDiagramSnapshotLayout {
            area,
            inner,
            index: 0,
            total: 1,
        },
        PinnedDiagramSnapshotView {
            focused,
            scroll_x,
            scroll_y,
            zoom_percent,
        },
    )
}

#[cfg(test)]
pub(crate) fn debug_probe_pinned_diagram_with_font(
    diagram: &info_widget::DiagramInfo,
    area: Rect,
    inner: Rect,
    focused: bool,
    scroll_x: i32,
    scroll_y: i32,
    zoom_percent: u8,
    font_size: Option<(u16, u16)>,
) -> PinnedDiagramLiveDebugSnapshot {
    build_pinned_diagram_live_snapshot_with_font(
        diagram,
        PinnedDiagramSnapshotLayout {
            area,
            inner,
            index: 0,
            total: 1,
        },
        PinnedDiagramSnapshotView {
            focused,
            scroll_x,
            scroll_y,
            zoom_percent,
        },
        font_size,
    )
}

thread_local! {
    static PINNED_DIAGRAM_DEBUG_STATE: RefCell<PinnedDiagramDebugState> = RefCell::new(PinnedDiagramDebugState::default());
}

fn with_pinned_diagram_debug<R>(f: impl FnOnce(&PinnedDiagramDebugState) -> R) -> R {
    PINNED_DIAGRAM_DEBUG_STATE.with(|state| f(&state.borrow()))
}

pub(super) fn with_pinned_diagram_debug_mut<R>(
    f: impl FnOnce(&mut PinnedDiagramDebugState) -> R,
) -> R {
    PINNED_DIAGRAM_DEBUG_STATE.with(|state| f(&mut state.borrow_mut()))
}

pub(crate) fn pinned_diagram_debug_json() -> Option<serde_json::Value> {
    let live_snapshot = with_pinned_diagram_debug(|state| state.live_snapshot.clone());
    serde_json::to_value(serde_json::json!({
        "live": live_snapshot,
    }))
    .ok()
}

pub(crate) fn clear_pinned_diagram_debug_snapshot() {
    with_pinned_diagram_debug_mut(|debug| {
        debug.live_snapshot = None;
    });
}

pub(crate) fn reset_pinned_diagram_debug_snapshot() {
    clear_pinned_diagram_debug_snapshot();
}
