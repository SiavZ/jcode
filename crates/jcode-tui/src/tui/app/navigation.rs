// Purpose: Give overlays and the jump-to-bottom gesture priority over pane hit testing.
// Invariants: Keep the pill press paired with its drag and release and report the scroll-only decision to tracing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1642_panel_dismiss.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_session_todo_mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_transcript_scroll_perf.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_link_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_viewport.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/badge_partial_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_zoom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/grouped_dm_badge.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/side_pane_extent.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/side_panel_input_tests.rs
#[path = "navigation_diagram_fit.rs"]
mod diagram_fit;
#[path = "navigation_trace.rs"]
mod trace;
use super::*;
#[path = "navigation_repository_links.rs"]
mod repository_links;

use crate::tui::ui::input_ui;
use ratatui::layout::Rect;

#[path = "panel_controls.rs"]
mod panel_controls;

use trace::*;

mod chat;
mod diagram;
mod mouse;
mod panels;
mod targets;
mod wheel;

impl App {
    fn handle_overlay_mouse_event(&mut self, mouse: MouseEvent) -> Option<(bool, &'static str)> {
        // A pill click owns its drag and release after the pill disappears.
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.jump_to_bottom_mouse_down = false,
            MouseEventKind::Up(MouseButton::Left) if self.jump_to_bottom_mouse_down => {
                self.jump_to_bottom_mouse_down = false;
                return Some((false, "jump_to_bottom_pill_release"));
            }
            MouseEventKind::Drag(MouseButton::Left) if self.jump_to_bottom_mouse_down => {
                return Some((false, "jump_to_bottom_pill_drag"));
            }
            _ => {}
        }

        if self.panel_image_preview.is_some() {
            if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left)) {
                self.close_panel_image_preview();
            }
            return Some((false, "panel_image_preview"));
        }

        if self.commit_log_overlay.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::CommitLogOverlay, -1);
                    return Some((true, "commit_log_overlay_scroll_up"));
                }
                MouseEventKind::ScrollDown => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::CommitLogOverlay, 1);
                    return Some((true, "commit_log_overlay_scroll_down"));
                }
                _ => return Some((false, "commit_log_overlay_non_scroll")),
            }
        }

        if self.changelog_scroll.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::ChangelogOverlay, -1);
                    return Some((true, "changelog_overlay_scroll_up"));
                }
                MouseEventKind::ScrollDown => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::ChangelogOverlay, 1);
                    return Some((true, "changelog_overlay_scroll_down"));
                }
                _ => {
                    // Let the shared copy-selection machinery handle press/drag/
                    // release so text in the overlay can be selected and copied,
                    // just like the chat viewport. Mouse capture otherwise blocks
                    // native terminal selection here.
                    if let Some(scroll_only) = self.handle_copy_selection_mouse(mouse) {
                        return Some((scroll_only, "changelog_overlay_copy_selection"));
                    }
                    return Some((false, "changelog_overlay_non_scroll"));
                }
            }
        }

        if self.help_scroll.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::HelpOverlay, -1);
                    return Some((true, "help_overlay_scroll_up"));
                }
                MouseEventKind::ScrollDown => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::HelpOverlay, 1);
                    return Some((true, "help_overlay_scroll_down"));
                }
                _ => return Some((false, "help_overlay_non_scroll")),
            }
        }

        if self.model_status_scroll.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::ModelStatusOverlay, -1);
                    return Some((true, "model_status_overlay_scroll_up"));
                }
                MouseEventKind::ScrollDown => {
                    self.enqueue_mouse_scroll(MouseScrollTarget::ModelStatusOverlay, 1);
                    return Some((true, "model_status_overlay_scroll_down"));
                }
                _ => return Some((false, "model_status_overlay_non_scroll")),
            }
        }

        if let Some(ref picker_cell) = self.session_picker_overlay {
            // Route wheel events over the preview pane through the shared
            // scroll-momentum queue so the picker scrolls with the same smooth
            // easing as the main chat viewport. List-pane wheels step the
            // (discrete) selection immediately; other mouse events are ignored.
            let direction = match mouse.kind {
                MouseEventKind::ScrollUp => Some(-1i16),
                MouseEventKind::ScrollDown => Some(1i16),
                _ => None,
            };
            if let Some(direction) = direction {
                let (over_preview, over_list) = {
                    let picker = picker_cell.borrow();
                    (
                        picker.mouse_over_preview(mouse.column, mouse.row),
                        picker.mouse_over_list(mouse.column, mouse.row),
                    )
                };
                if over_preview {
                    self.enqueue_mouse_scroll(MouseScrollTarget::SessionPickerPreview, direction);
                    return Some((true, "session_picker_preview_scroll"));
                } else if over_list {
                    picker_cell.borrow_mut().step_list_selection(direction);
                    return Some((false, "session_picker_list_step"));
                }
            }
            return Some((false, "session_picker_overlay"));
        }
        if let Some(ref picker_cell) = self.login_picker_overlay {
            picker_cell.borrow_mut().handle_overlay_mouse(mouse);
            return Some((false, "login_picker_overlay"));
        }
        if let Some(ref picker_cell) = self.account_picker_overlay {
            picker_cell.borrow_mut().handle_overlay_mouse(mouse);
            return Some((false, "account_picker_overlay"));
        }
        None
    }
}
