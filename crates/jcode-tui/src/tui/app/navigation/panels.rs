// Purpose: Normalize pane focus and handle page, image zoom and scroll controls.
// Invariants: Bound offsets to the rendered pane and keep hidden content from retaining focus.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/commands/help.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/navigation_repository_links.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// └── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn diagram_available(&self) -> bool {
        self.diagram_mode == crate::config::DiagramDisplayMode::Pinned
            && self.diagram_pane_enabled
            && !crate::tui::mermaid::get_active_diagrams().is_empty()
    }

    pub(in crate::tui::app) fn normalize_diagram_state(&mut self) {
        if self.diagram_mode != crate::config::DiagramDisplayMode::Pinned {
            self.diagram_focus = false;
            self.diagram_index = 0;
            self.diagram_scroll_x = 0;
            self.diagram_scroll_y = 0;
            self.last_visible_diagram_hash = None;
            return;
        }
        if !self.diagram_pane_enabled {
            self.diagram_focus = false;
        }

        let diagram_count = crate::tui::mermaid::get_active_diagrams().len();
        if diagram_count == 0 {
            self.diagram_focus = false;
            self.diagram_index = 0;
            self.diagram_scroll_x = 0;
            self.diagram_scroll_y = 0;
            self.last_visible_diagram_hash = None;
            return;
        }

        if self.diagram_index >= diagram_count {
            self.diagram_index = 0;
            self.diagram_scroll_x = 0;
            self.diagram_scroll_y = 0;
        }

        self.last_visible_diagram_hash = self.current_visible_diagram_hash();
    }

    pub(in crate::tui::app) fn set_diagram_focus(&mut self, focus: bool) {
        if self.diagram_focus == focus {
            return;
        }
        self.diagram_focus = focus;
        self.diff_pane_focus = false;
        if focus {
            self.set_status_notice("Focus: diagram (hjkl pan, [/] zoom, +/- resize)");
        } else {
            self.set_status_notice("Focus: chat");
        }
    }

    /// Mirrors the renderer: a File diff pane is only drawn once an edit exists.
    pub(in crate::tui::app) fn diff_pane_visible(&self) -> bool {
        !crate::tui::TuiState::swarm_panel_full_page(self)
            && (self.side_panel.focused_page().is_some()
                || (self.diff_mode.is_file() && self.display_edit_tool_message_count > 0))
    }

    pub(in crate::tui::app) fn set_diff_pane_focus(&mut self, focus: bool) {
        if self.diff_pane_focus == focus {
            return;
        }
        self.diff_pane_focus = focus;
        self.diagram_focus = false;
        if focus {
            if self.side_panel.focused_page_id.as_deref()
                == Some(super::super::split_view::SPLIT_VIEW_PAGE_ID)
            {
                self.set_status_notice(
                    "Focus: split view (j/k scroll, Esc to return, Ctrl+H back to chat)",
                );
            } else if self.side_panel.focused_page().is_some() {
                self.set_status_notice(
                    "Focus: side pane (j/k scroll, h/l pan diagrams, Esc to return)",
                );
            } else {
                self.set_status_notice("Focus: side pane (j/k scroll, Esc to return)");
            }
        } else {
            self.set_status_notice("Focus: chat");
        }
    }

    pub(in crate::tui::app) fn pan_diff_pane_x(&mut self, dx: i32) {
        self.diff_pane_scroll_x = self
            .diff_pane_scroll_x
            .saturating_add(dx)
            .clamp(-4096, 4096);
    }

    pub(in crate::tui::app) fn close_panel_image_preview(&mut self) {
        self.panel_image_preview = None;
        crate::tui::mermaid::clear_image_state();
    }

    pub(in crate::tui::app) fn adjust_side_panel_image_zoom(&mut self, delta_percent: i16) {
        let current = self.side_panel_image_zoom_percent as i16;
        let next = current.saturating_add(delta_percent).clamp(25, 250) as u8;
        if next == self.side_panel_image_zoom_percent {
            return;
        }
        self.side_panel_image_zoom_percent = next;
        self.diff_pane_scroll_x = 0;
        crate::tui::clear_side_panel_render_caches();
        crate::tui::mermaid::clear_image_state();
        self.set_status_notice(format!("Side image zoom: {}%", next));
    }

    pub(in crate::tui::app) fn reset_side_panel_image_zoom(&mut self) {
        if self.side_panel_image_zoom_percent == 100 {
            return;
        }
        self.side_panel_image_zoom_percent = 100;
        self.diff_pane_scroll_x = 0;
        crate::tui::clear_side_panel_render_caches();
        crate::tui::mermaid::clear_image_state();
        self.set_status_notice("Side image zoom: fit".to_string());
    }

    pub(in crate::tui::app) fn handle_diff_pane_focus_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        if !self.diff_pane_focus || modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }

        let line_amount = self.side_pane_line_scroll_amount();
        let page_amount = self.side_pane_page_scroll_amount();

        match code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.side_pane_scroll_by(line_amount as isize);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.side_pane_scroll_by(-(line_amount as isize));
            }
            KeyCode::Char('d') | KeyCode::PageDown => {
                self.side_pane_scroll_by(page_amount as isize);
            }
            KeyCode::Char('u') | KeyCode::PageUp => {
                self.side_pane_scroll_by(-(page_amount as isize));
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.diff_pane_scroll = 0;
                self.diff_pane_auto_scroll = false;
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.diff_pane_scroll = usize::MAX;
                self.diff_pane_auto_scroll = true;
            }
            KeyCode::Tab if self.side_panel.focused_page().is_some() => {
                self.focus_adjacent_side_panel_page(1);
            }
            KeyCode::BackTab if self.side_panel.focused_page().is_some() => {
                self.focus_adjacent_side_panel_page(-1);
            }
            KeyCode::Char('h') | KeyCode::Left if self.side_panel.focused_page().is_some() => {
                self.pan_diff_pane_x(-4);
            }
            KeyCode::Char('l') | KeyCode::Right if self.side_panel.focused_page().is_some() => {
                self.pan_diff_pane_x(4);
            }
            KeyCode::Char('+') | KeyCode::Char('=') if self.side_panel.focused_page().is_some() => {
                self.adjust_side_panel_image_zoom(10);
            }
            KeyCode::Char('-') if self.side_panel.focused_page().is_some() => {
                self.adjust_side_panel_image_zoom(-10);
            }
            KeyCode::Char('0') if self.side_panel.focused_page().is_some() => {
                self.reset_side_panel_image_zoom();
            }
            KeyCode::Esc => {
                self.set_diff_pane_focus(false);
            }
            _ => {}
        }

        true
    }

    fn focus_adjacent_side_panel_page(&mut self, delta: isize) {
        let page_count = self.side_panel.pages.len();
        if page_count < 2 {
            return;
        }

        let current_index = self
            .side_panel
            .focused_page_id
            .as_deref()
            .and_then(|focused_id| {
                self.side_panel
                    .pages
                    .iter()
                    .position(|page| page.id == focused_id)
            })
            .unwrap_or(0);
        let next_index = (current_index as isize + delta).rem_euclid(page_count as isize) as usize;

        let next_id = self.side_panel.pages[next_index].id.clone();
        self.side_panel.focused_page_id = Some(next_id.clone());
        self.last_side_panel_focus_id = Some(next_id);
        self.diff_pane_scroll = 0;
        self.diff_pane_auto_scroll = true;
        crate::tui::clear_side_panel_render_caches();
    }

    pub(in crate::tui::app) fn side_pane_has_visual_images(&self) -> bool {
        if self.side_panel_user_hidden {
            return false;
        }
        self.side_pane_has_visual_images_ignoring_user_hidden()
    }

    pub(in crate::tui::app) fn side_pane_has_visual_images_ignoring_user_hidden(&self) -> bool {
        // Images now render inline in the transcript flow, not in the side
        // panel, so they no longer drive the side-panel visibility heuristics.
        false
    }

    pub(in crate::tui::app) fn update_pinned_images_auto_hide(&mut self) -> bool {
        // Images render inline in the transcript now, so there is no longer a
        // pinned-image side panel to auto-reveal or auto-hide.
        self.pinned_images_auto_hide_deadline = None;
        self.pinned_images_seen_count = 0;
        false
    }

    fn side_pane_line_scroll_amount(&self) -> usize {
        if self.side_pane_has_visual_images() {
            1
        } else {
            3
        }
    }

    fn side_pane_page_scroll_amount(&self) -> usize {
        if self.side_pane_has_visual_images() {
            8
        } else {
            20
        }
    }

    /// Scroll the shared right side pane by `delta` lines (negative = up).
    ///
    /// All side-pane scroll paths (keyboard, mouse wheel, native scrollbar)
    /// funnel through here so they share the same semantics:
    /// - a stored `usize::MAX` (follow-bottom) offset is first resolved to the
    ///   renderer's last effective scroll so relative motion works from the
    ///   position actually on screen, and
    /// - downward motion clamps to the renderer's last known max scroll so the
    ///   offset cannot accumulate invisible "phantom" overscroll that would
    ///   have to be unwound before upward scrolling moves the view again.
    ///
    /// Returns `true` if the stored offset changed.
    pub(in crate::tui::app) fn side_pane_scroll_by(&mut self, delta: isize) -> bool {
        let rendered_max = crate::tui::ui::last_diff_pane_max_scroll();
        // A rendered frame exists when the pane reported any content lines,
        // even if everything fits (max scroll 0).
        let has_rendered_frame = rendered_max > 0 || crate::tui::ui::pinned_pane_total_lines() > 0;
        let stored = self.diff_pane_scroll;
        let mut current = if stored == usize::MAX {
            crate::tui::ui::last_diff_pane_effective_scroll()
        } else {
            stored
        };
        if has_rendered_frame {
            // Drop any phantom offset beyond the rendered extent (content may
            // have shrunk since the offset was stored) so motion is applied to
            // the position actually on screen.
            current = current.min(rendered_max);
        }
        let next = if delta < 0 {
            current.saturating_sub(delta.unsigned_abs())
        } else if has_rendered_frame {
            current
                .saturating_add(delta.unsigned_abs())
                .min(rendered_max)
        } else {
            // No frame rendered yet: allow the motion and let the renderer
            // clamp on the next draw.
            current.saturating_add(delta.unsigned_abs())
        };
        self.diff_pane_scroll = next;
        self.diff_pane_auto_scroll = false;
        stored != next
    }
}
