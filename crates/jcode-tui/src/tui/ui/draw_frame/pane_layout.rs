// Purpose: Split the frame into chat, diagram and side panes, and draw the two side surfaces.
// Invariants: The diagram pane and the side pane are never both open. The chat column keeps its minimum size or the pane is dropped.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/pane_layout.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_layout.rs
// └── external: ratatui [runtime]
use super::*;
use crate::tui::ui::diagram_pane::{
    draw_pinned_diagram, estimate_pinned_diagram_pane_height, estimate_pinned_diagram_pane_width,
};

/// The horizontal and vertical split of one frame, and what each pane shows.
pub(super) struct PaneLayout {
    pub(super) swarm_page_active: bool,
    pub(super) diagram_mode: crate::config::DiagramDisplayMode,
    pub(super) diagram_count: usize,
    pub(super) selected_index: usize,
    pub(super) pane_position: crate::config::DiagramPanePosition,
    pub(super) has_side_panel_content: bool,
    pub(super) has_file_diff_edits: bool,
    pub(super) side_panel_fullscreen: bool,
    pub(super) pinned_diagram: Option<mermaid::DiagramInfo>,
    pub(super) diagram_focus: bool,
    pub(super) diagram_scroll_x: i32,
    pub(super) diagram_scroll_y: i32,
    pub(super) chat_area: Rect,
    pub(super) diagram_area: Option<Rect>,
    pub(super) diff_pane_area: Option<Rect>,
}

/// Split the frame into the chat column, the diagram pane and the side pane.
pub(super) fn split_panes(app: &dyn TuiState, area: Rect) -> PaneLayout {
    let swarm_page_active = app.swarm_panel_full_page();

    // Check diagram display mode and get active diagrams early so we can
    // determine the horizontal split before computing input width etc.
    let diagram_mode = app.diagram_mode();
    let diagrams = super::mermaid::get_active_diagrams();
    let diagram_count = diagrams.len();
    let selected_index = if diagram_count > 0 {
        app.diagram_index().min(diagram_count - 1)
    } else {
        0
    };
    let pane_enabled = app.diagram_pane_enabled();
    let pane_position = app.diagram_pane_position();
    let has_side_panel_content = !swarm_page_active && app.side_panel().focused_page().is_some();
    let diff_mode = app.diff_mode();
    let has_file_diff_edits =
        !swarm_page_active && diff_mode.is_file() && app.has_display_edit_tool_messages();
    let has_right_side_pane_content = has_side_panel_content || has_file_diff_edits;
    // Fullscreen side panel replaces the transcript area; status line and input stay.
    let side_panel_fullscreen = has_side_panel_content && app.side_panel_fullscreen();
    // Regular side-panel pages and full-file diffs share the right-hand surface.
    // Suppress a separate diagram pane to avoid a triple-split layout.
    let suppress_side_diagram = has_right_side_pane_content;
    let pinned_diagram = if !swarm_page_active
        && diagram_mode == crate::config::DiagramDisplayMode::Pinned
        && pane_enabled
        && !suppress_side_diagram
    {
        diagrams.get(selected_index).cloned()
    } else {
        None
    };
    let diagram_focus = app.diagram_focus();
    let (diagram_scroll_x, diagram_scroll_y) = app.diagram_scroll();

    // Compute layout depending on pane position (Side = right column, Top = above chat).
    let (chat_area, diagram_area) = if let Some(diagram) = pinned_diagram.as_ref() {
        match pane_position {
            crate::config::DiagramPanePosition::Side => {
                const MIN_DIAGRAM_WIDTH: u16 = 24;
                const MIN_CHAT_WIDTH: u16 = 20;
                let max_diagram = area.width.saturating_sub(MIN_CHAT_WIDTH);
                if max_diagram >= MIN_DIAGRAM_WIDTH {
                    let ratio = app.diagram_pane_ratio().clamp(25, 100) as u32;
                    let ratio_target = ((area.width as u32 * ratio) / 100) as u16;
                    let needed =
                        estimate_pinned_diagram_pane_width(diagram, area.height, MIN_DIAGRAM_WIDTH);
                    // The configured ratio is the upper bound for the pane so the
                    // transcript (which still renders the diagram inline) is never
                    // crushed. Shrink below the ratio when a diagram is narrow
                    // enough to need less, but do not grow past it: a large/tall
                    // diagram just scales down to fit the pane instead of eating
                    // the chat column.
                    let diagram_width = ratio_target
                        .min(needed.max(MIN_DIAGRAM_WIDTH))
                        .max(MIN_DIAGRAM_WIDTH)
                        .min(max_diagram);
                    let chat_width = area.width.saturating_sub(diagram_width);
                    if diagram_width > 0 && chat_width > 0 {
                        let chat = Rect {
                            x: area.x,
                            y: area.y,
                            width: chat_width,
                            height: area.height,
                        };
                        let diag = Rect {
                            x: area.x + chat_width,
                            y: area.y,
                            width: diagram_width,
                            height: area.height,
                        };
                        (chat, Some(diag))
                    } else {
                        (area, None)
                    }
                } else {
                    (area, None)
                }
            }
            crate::config::DiagramPanePosition::Top => {
                const MIN_DIAGRAM_HEIGHT: u16 = 6;
                const MIN_CHAT_HEIGHT: u16 = 8;
                let max_diagram = area.height.saturating_sub(MIN_CHAT_HEIGHT);
                if max_diagram >= MIN_DIAGRAM_HEIGHT {
                    let ratio = app.diagram_pane_ratio().clamp(20, 100) as u32;
                    let ratio_target = ((area.height as u32 * ratio) / 100) as u16;
                    let needed = estimate_pinned_diagram_pane_height(
                        diagram,
                        area.width,
                        MIN_DIAGRAM_HEIGHT,
                    );
                    // Cap the pane at the configured ratio so the transcript keeps
                    // its rows; shrink below it when the diagram is short. A tall
                    // diagram scales down to fit rather than swallowing the chat.
                    let diagram_height = ratio_target
                        .min(needed.max(MIN_DIAGRAM_HEIGHT))
                        .max(MIN_DIAGRAM_HEIGHT)
                        .min(max_diagram);
                    let chat_height = area.height.saturating_sub(diagram_height);
                    if diagram_height > 0 && chat_height > 0 {
                        let diag = Rect {
                            x: area.x,
                            y: area.y,
                            width: area.width,
                            height: diagram_height,
                        };
                        let chat = Rect {
                            x: area.x,
                            y: area.y + diagram_height,
                            width: area.width,
                            height: chat_height,
                        };
                        (chat, Some(diag))
                    } else {
                        (area, None)
                    }
                } else {
                    (area, None)
                }
            }
        }
    } else {
        (area, None)
    };

    let needs_side_pane = has_right_side_pane_content && !side_panel_fullscreen;

    let (chat_area, diff_pane_area) = if needs_side_pane {
        const MIN_DIFF_WIDTH: u16 = 30;
        const MIN_CHAT_WIDTH: u16 = 20;
        let effective_ratio = app.diagram_pane_ratio().clamp(25, 100) as u32;
        let max_diff = chat_area.width.saturating_sub(MIN_CHAT_WIDTH);
        if max_diff >= MIN_DIFF_WIDTH {
            let diff_width = (((chat_area.width as u32 * effective_ratio) / 100) as u16)
                .max(MIN_DIFF_WIDTH)
                .min(max_diff);
            let new_chat_width = chat_area.width.saturating_sub(diff_width);
            let chat = Rect {
                x: chat_area.x,
                y: chat_area.y,
                width: new_chat_width,
                height: chat_area.height,
            };
            let diff = Rect {
                x: chat_area.x + new_chat_width,
                y: chat_area.y,
                width: diff_width,
                height: chat_area.height,
            };
            (chat, Some(diff))
        } else {
            (chat_area, None)
        }
    } else {
        (chat_area, None)
    };

    PaneLayout {
        swarm_page_active,
        diagram_mode,
        diagram_count,
        selected_index,
        pane_position,
        has_side_panel_content,
        has_file_diff_edits,
        side_panel_fullscreen,
        pinned_diagram,
        diagram_focus,
        diagram_scroll_x,
        diagram_scroll_y,
        chat_area,
        diagram_area,
        diff_pane_area,
    }
}

/// Draw the pinned diagram, then the side panel or the file diff.
pub(super) fn draw_side_surfaces(
    frame: &mut Frame,
    app: &dyn TuiState,
    panes: &PaneLayout,
    diff_pane_area: Option<Rect>,
    prepared: &PreparedChatFrame,
    mut debug_capture: Option<&mut FrameCaptureBuilder>,
) {
    let PaneLayout {
        diagram_count,
        selected_index,
        pane_position,
        has_side_panel_content,
        has_file_diff_edits,
        ref pinned_diagram,
        diagram_focus,
        diagram_scroll_x,
        diagram_scroll_y,
        diagram_area,
        ..
    } = *panes;
    crate::tui::reset_pinned_diagram_debug_snapshot();
    // Render pinned diagram if we have one
    if let (Some(diagram_info), Some(area)) = (pinned_diagram, diagram_area) {
        if let Some(ref mut capture) = debug_capture {
            capture.render_order.push("draw_pinned_diagram".to_string());
        }
        draw_pinned_diagram(
            frame,
            diagram_info,
            area,
            selected_index,
            diagram_count,
            diagram_focus,
            diagram_scroll_x,
            diagram_scroll_y,
            app.diagram_zoom(),
            pane_position,
            app.diagram_pane_animating(),
        );
    }

    crate::tui::clear_side_panel_debug_snapshot();
    if let Some(diff_area) = diff_pane_area {
        if has_side_panel_content {
            if let Some(ref mut capture) = debug_capture {
                capture
                    .render_order
                    .push("draw_side_panel_markdown".to_string());
            }
            draw_side_panel_markdown(
                frame,
                diff_area,
                app,
                app.side_panel(),
                app.diff_pane_scroll(),
                app.diff_pane_focus(),
                app.centered_mode(),
            );
        } else if has_file_diff_edits {
            if let Some(ref mut capture) = debug_capture {
                capture.render_order.push("draw_file_diff_view".to_string());
            }
            draw_file_diff_view(
                frame,
                diff_area,
                app,
                prepared,
                app.diff_pane_scroll(),
                app.diff_pane_focus(),
            );
        }
    }
}
