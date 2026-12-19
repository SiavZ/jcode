// Purpose: Translate pane presses, drags and edge holds into selection and scrolling.
// Invariants: Keep the drag in its anchor pane and let the caret control composer scrolling.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// └── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
use super::*;

impl App {
    /// Drive browser-style continuous edge auto-scroll while a mouse drag is
    /// held at the top/bottom edge of a pane. Called once per UI tick; returns
    /// true if it scrolled (so the caller can request a redraw).
    pub(in crate::tui::app) fn progress_copy_selection_edge_autoscroll(&mut self) -> bool {
        let Some((pane, upward)) = self.copy_selection_edge_autoscroll else {
            return false;
        };
        // Only active during an in-progress mouse drag selection.
        if !self.copy_selection_dragging {
            self.copy_selection_edge_autoscroll = None;
            return false;
        }
        if pane == crate::tui::CopySelectionPane::Input {
            let changed = self.step_copy_selection_scroll(pane, upward);
            self.mirror_input_copy_selection(MouseEventKind::Drag(MouseButton::Left));
            return changed;
        }
        // Extend the selection to the current edge line, then scroll once more.
        if let Some(point) = crate::tui::ui::copy_pane_autoscroll_edge_point(pane, upward) {
            self.update_selection_with_point(point, true);
        }
        self.step_copy_selection_scroll(pane, upward)
    }

    fn copy_selection_scroll_target(
        pane: crate::tui::CopySelectionPane,
    ) -> Option<super::super::MouseScrollTarget> {
        match pane {
            crate::tui::CopySelectionPane::Chat => Some(super::super::MouseScrollTarget::Chat),
            crate::tui::CopySelectionPane::SidePane => {
                Some(super::super::MouseScrollTarget::SidePane)
            }
            // The composer scrolls with the caret, not the mouse wheel.
            crate::tui::CopySelectionPane::Input => None,
        }
    }

    /// Step the drag edge autoscroll by exactly one line. The drag's rate is the
    /// `REDRAW_COPY_AUTOSCROLL` tick, so this must not use the wheel's queue.
    fn step_copy_selection_scroll(
        &mut self,
        pane: crate::tui::CopySelectionPane,
        upward: bool,
    ) -> bool {
        if pane == crate::tui::CopySelectionPane::Input {
            let Some(mut point) = crate::tui::ui::copy_pane_autoscroll_edge_point(pane, upward)
            else {
                return false;
            };
            let last = Self::line_count(pane).unwrap_or(0).saturating_sub(1);
            let next = if upward {
                point.abs_line.saturating_sub(1)
            } else {
                point.abs_line.saturating_add(1).min(last)
            };
            if next == point.abs_line {
                return false;
            }
            point.abs_line = next;
            let scroll = Self::first_visible_copy_point(pane)
                .map(|point| point.abs_line)
                .unwrap_or(0);
            self.input_selection_scroll = Some(if upward {
                scroll.saturating_sub(1)
            } else {
                scroll.saturating_add(1)
            });
            point.column = if upward {
                0
            } else {
                Self::line_width(pane, next).unwrap_or(0)
            };
            self.update_selection_with_point(point, true);
            return true;
        }
        let Some(target) = Self::copy_selection_scroll_target(pane) else {
            return false;
        };
        self.apply_mouse_scroll_step(target, if upward { -1 } else { 1 })
    }

    fn scroll_copy_selection_pane(
        &mut self,
        pane: crate::tui::CopySelectionPane,
        upward: bool,
    ) -> bool {
        let Some(target) = Self::copy_selection_scroll_target(pane) else {
            return false;
        };
        self.enqueue_mouse_scroll(target, if upward { -1 } else { 1 });
        true
    }

    pub(in crate::tui::app) fn handle_copy_selection_mouse(
        &mut self,
        mouse: MouseEvent,
    ) -> Option<bool> {
        self.handle_copy_selection_mouse_with(mouse, super::super::helpers::copy_to_clipboard)
    }

    pub(in crate::tui::app) fn handle_copy_selection_mouse_with<F>(
        &mut self,
        mouse: MouseEvent,
        copy_text: F,
    ) -> Option<bool>
    where
        F: FnOnce(&str) -> bool,
    {
        let point = crate::tui::ui::copy_point_from_screen(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let point = point?;
                self.input_selection_scroll = (point.pane == crate::tui::CopySelectionPane::Input)
                    .then(|| Self::first_visible_copy_point(point.pane).map(|point| point.abs_line))
                    .flatten();
                if self.copy_selection_mode {
                    self.copy_selection_dragging = true;
                    self.copy_selection_pending_anchor = None;
                    self.update_selection_with_point(point, false);
                } else {
                    self.copy_selection_pending_anchor = Some(point);
                    self.copy_selection_dragging = false;
                    self.copy_selection_anchor = None;
                    self.copy_selection_cursor = None;
                    self.copy_selection_goal_column = None;
                }
                Some(false)
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if !self.copy_selection_dragging {
                    let pending = self.copy_selection_pending_anchor?;
                    // Motion may skip directly past the pane before the first
                    // drag event. Clamp it just like an already-active drag.
                    let point = crate::tui::ui::copy_pane_drag_point(
                        pending.pane,
                        mouse.column,
                        mouse.row,
                    )?;
                    // Kitty reports mouse motion at pixel granularity, so a
                    // plain click with sub-cell hand jitter still delivers
                    // Drag events for the *same* cell between press and
                    // release. That is not a selection drag: keep the press
                    // armed as a pending click so the release can fall
                    // through to the click handlers (inline-image expand
                    // badge, link open) instead of being swallowed as an
                    // empty selection.
                    if point == pending {
                        return Some(false);
                    }
                    self.copy_selection_pending_anchor = None;
                    self.copy_selection_dragging = true;
                    self.collapse_selection_to(pending);
                    self.update_selection_with_point(point, true);
                    // Composer drags must arm the edge tick on this first
                    // motion too, including a pointer held still afterward.
                    if pending.pane != crate::tui::CopySelectionPane::Input {
                        return Some(false);
                    }
                }
                let active_pane = self.current_copy_selection_pane();
                // Browser-style edge auto-scroll: if the drag is at the top/bottom
                // boundary row of the active pane, keep scrolling so the selection can
                // extend past the currently visible transcript. This takes priority
                // over a plain in-pane update so reaching the edge pulls in more rows.
                // We also arm a tick-driven autoscroll so it keeps going while the
                // mouse is simply held at the edge (no further movement needed), just
                // like dragging a selection past the edge of a browser window.
                if let Some(pane) = active_pane
                    && let Some((edge_point, upward)) =
                        crate::tui::ui::copy_pane_vertical_edge_point(pane, mouse.column, mouse.row)
                {
                    self.update_selection_with_point(edge_point, true);
                    // Nudge once when the drag first enters the edge band (or
                    // flips direction). While it stays in the band the tick loop
                    // owns scrolling, so moving the cursor within the band cannot
                    // outpace a cursor held still.
                    if self.copy_selection_edge_autoscroll != Some((pane, upward)) {
                        self.step_copy_selection_scroll(pane, upward);
                        self.copy_selection_edge_autoscroll = Some((pane, upward));
                    }
                    return Some(false);
                }
                // Left the edge: stop the continuous autoscroll.
                self.copy_selection_edge_autoscroll = None;
                // Resolve the drag target, clamping vertical overshoot (e.g. a
                // drag into the blank space below the last line) to the nearest
                // in-bounds line edge so the boundary line is fully selected,
                // just like native terminal/browser selection.
                let resolved = active_pane.and_then(|pane| {
                    crate::tui::ui::copy_pane_drag_point(pane, mouse.column, mouse.row)
                });
                if let Some(point) = resolved.filter(|point| Some(point.pane) == active_pane) {
                    self.update_selection_with_point(point, true);
                }
                Some(false)
            }
            MouseEventKind::Up(MouseButton::Left) => {
                // Clear any armed (un-dragged) press anchor; a plain click does
                // not start a selection.
                self.copy_selection_pending_anchor = None;
                self.copy_selection_edge_autoscroll = None;
                self.input_selection_scroll = None;
                if !self.copy_selection_dragging {
                    // A press+release with no drag is a plain click, not a
                    // selection. While actively in copy-selection mode we still
                    // consume it (so a stray click does not leak into the chat),
                    // but in normal mode we must let it fall through to the
                    // click handlers (inline-image expand badge, link open).
                    // Returning `Some(false)` here would swallow those clicks,
                    // since the `Down` arms `copy_selection_pending_anchor` and
                    // this branch runs before the expand/link checks.
                    return if self.copy_selection_mode {
                        Some(false)
                    } else {
                        None
                    };
                }
                self.copy_selection_dragging = false;
                let release_pane = self.current_copy_selection_pane();
                let resolved = release_pane.and_then(|pane| {
                    crate::tui::ui::copy_pane_drag_point(pane, mouse.column, mouse.row)
                });
                if let Some(point) = resolved.filter(|point| Some(point.pane) == release_pane) {
                    self.update_selection_with_point(point, true);
                }
                if self.copy_selection_mode {
                    return Some(false);
                }
                if !self.copy_current_selection_preserving_highlight(copy_text) {
                    self.exit_copy_selection_mode();
                }
                Some(false)
            }
            MouseEventKind::ScrollUp => {
                if !(self.copy_selection_mode
                    || self.copy_selection_dragging
                    || self.copy_selection_pending_anchor.is_some())
                {
                    return None;
                }
                // The composer is not wheel-scrollable: let wheel events over it
                // fall through to the normal chat scroll handling.
                point
                    .filter(|point| point.pane != crate::tui::CopySelectionPane::Input)
                    .map(|point| self.scroll_copy_selection_pane(point.pane, true))
                    .or_else(|| {
                        self.copy_selection_dragging
                            .then(|| self.current_copy_selection_pane())
                            .flatten()
                            .map(|pane| self.scroll_copy_selection_pane(pane, true))
                    })
            }
            MouseEventKind::ScrollDown => {
                if !(self.copy_selection_mode
                    || self.copy_selection_dragging
                    || self.copy_selection_pending_anchor.is_some())
                {
                    return None;
                }
                point
                    .filter(|point| point.pane != crate::tui::CopySelectionPane::Input)
                    .map(|point| self.scroll_copy_selection_pane(point.pane, false))
                    .or_else(|| {
                        self.copy_selection_dragging
                            .then(|| self.current_copy_selection_pane())
                            .flatten()
                            .map(|pane| self.scroll_copy_selection_pane(pane, false))
                    })
            }
            _ => None,
        }
    }
}
