// Purpose: Route mouse events through overlays, pane geometry, selection, badges and wheel handling.
// Invariants: Preserve hit-test priority and record a single decision for each traced event.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/latency.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_help.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/typing_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/reasoning_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_notches.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/turn/api_wait_input.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// └── crates/jcode-tui/src/tui/app/turn/stream_input.rs
use super::*;

impl App {
    /// Returns true if this was a scroll-only event (safe to defer redraw during streaming)
    pub(in crate::tui::app) fn handle_mouse_event(&mut self, mouse: MouseEvent) -> bool {
        let trace_scroll = tui_mouse_scroll_trace_enabled() && is_mouse_scroll_kind(mouse.kind);
        let trace_before = trace_scroll.then(|| MouseScrollTraceState::capture(self));
        macro_rules! finish_mouse_event {
            ($scroll_only:expr, $decision:expr) => {{
                let scroll_only = $scroll_only;
                if trace_scroll {
                    self.log_mouse_scroll_trace(
                        mouse,
                        $decision,
                        scroll_only,
                        trace_before.as_ref(),
                    );
                }
                return scroll_only;
            }};
        }

        if let Some((scroll_only, decision)) = self.handle_overlay_mouse_event(mouse) {
            finish_mouse_event!(scroll_only, decision);
        }
        self.normalize_diagram_state();
        let diagram_available = self.diagram_available();
        let layout = crate::tui::ui::last_layout_snapshot();
        let mut over_diagram = false;
        let mut over_diff_pane = false;
        let mut on_diagram_border = false;
        let mut input_area: Option<Rect> = None;
        let mut current_messages_area: Option<Rect> = None;
        let mut current_diagram_area: Option<Rect> = None;
        let mut terminal_width: u16 = 0;
        let mut terminal_height: u16 = 0;
        if let Some(layout) = layout {
            if crate::tui::TuiState::status_notice(self).as_deref()
                == Some(crate::tui::ui::SIDE_PANEL_DISMISSED_HINT)
                && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                && crate::tui::ui::side_panel_restore_area().is_some_and(|area| {
                    crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
                })
            {
                self.toggle_side_panel();
                finish_mouse_event!(false, "side_panel_restore");
            }
            if self.side_panel.focused_page().is_some()
                && !crate::tui::TuiState::swarm_panel_full_page(self)
                && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
                && layout
                    .diff_pane_area
                    .and_then(crate::tui::ui::side_panel_dismiss_area)
                    .is_some_and(|area| {
                        crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
                    })
            {
                self.dismiss_side_panel();
                finish_mouse_event!(false, "side_panel_dismiss");
            }
            current_messages_area = Some(layout.messages_area);
            current_diagram_area = layout.diagram_area;
            input_area = layout.input_area;
            terminal_width =
                layout.messages_area.width + layout.diagram_area.map(|a| a.width).unwrap_or(0);
            terminal_height =
                layout.messages_area.height + layout.diagram_area.map(|a| a.height).unwrap_or(0);
            if let Some(diagram_area) = layout.diagram_area {
                over_diagram =
                    crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, diagram_area);
                let is_side = matches!(
                    self.diagram_pane_position,
                    crate::config::DiagramPanePosition::Side
                );
                if is_side {
                    let border_x = diagram_area.x;
                    on_diagram_border = mouse.column >= border_x.saturating_sub(1)
                        && mouse.column <= border_x.saturating_add(1);
                } else {
                    let border_y = diagram_area.y.saturating_add(diagram_area.height);
                    on_diagram_border = mouse.row >= border_y.saturating_sub(1)
                        && mouse.row <= border_y.saturating_add(1);
                }
            }
            if let Some(diff_area) = layout.diff_pane_area {
                over_diff_pane =
                    crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, diff_area);
            }
            if diagram_available && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                if on_diagram_border {
                    self.diagram_pane_dragging = true;
                } else if over_diagram {
                    self.set_diagram_focus(true);
                } else {
                    self.set_diagram_focus(false);
                }
            }
        }

        let clicked_main_chat = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && !over_diff_pane
            && !over_diagram
            && !on_diagram_border;
        if clicked_main_chat {
            self.set_diff_pane_focus(false);
        }

        let todo_expand_area = crate::tui::ui::viewport::pinned_todo_more_area();
        let clicked_todo_control = todo_expand_area.is_some_and(|area| {
            crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
        });
        let clicked_expanded_todo_card = self.pinned_todos_expanded
            && crate::tui::ui::viewport::pinned_todo_card_area().is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            });
        let clicked_compact_expandable_todo_card = !self.pinned_todos_expanded
            && todo_expand_area.is_some()
            && crate::tui::ui::viewport::pinned_todo_card_area().is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            });
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && (clicked_todo_control
                || clicked_expanded_todo_card
                || clicked_compact_expandable_todo_card)
        {
            self.pinned_todos_expanded = !self.pinned_todos_expanded;
            crate::tui::ui::viewport::reset_pinned_todo_scroll();
            finish_mouse_event!(false, "pinned_todos_toggle");
        }

        // The "Jump to bottom" pill. Checked before copy-selection so a click
        // on it never arms a text selection anchor.
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
            && self.auto_scroll_paused
            && crate::tui::ui::viewport::jump_to_bottom_area().is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            })
        {
            self.jump_to_bottom_mouse_down = true;
            if self.mouse_scroll_target == Some(MouseScrollTarget::Chat) {
                self.mouse_scroll_target = None;
                self.mouse_scroll_queue = 0;
                self.last_mouse_scroll = None;
            }
            self.jump_to_chat_bottom();
            crate::tui::ui::viewport::set_jump_to_bottom_area(None);
            finish_mouse_event!(false, "jump_to_bottom_pill");
        }

        if self.pinned_todos_expanded
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
            && crate::tui::ui::viewport::pinned_todo_scroll_area().is_some_and(|area| {
                crate::tui::layout_utils::point_in_rect(mouse.column, mouse.row, area)
            })
        {
            let delta = if matches!(mouse.kind, MouseEventKind::ScrollUp) {
                -(Self::MOUSE_SCROLL_INTENT_LINES as isize)
            } else {
                Self::MOUSE_SCROLL_INTENT_LINES as isize
            };
            crate::tui::ui::viewport::scroll_pinned_todos(delta);
            finish_mouse_event!(false, "pinned_todos_scroll");
        }

        // A left press in the composer moves the caret first (native text-field
        // behavior), then falls through so the shared copy-selection machinery
        // can arm a drag anchor: click repositions the cursor, drag selects the
        // text being typed (issue #430).
        let clicked_input_cursor = if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        {
            input_area.and_then(|area| {
                input_ui::input_cursor_pos_from_screen(
                    self,
                    area,
                    input_ui::next_input_prompt_number(self),
                    mouse.column,
                    mouse.row,
                )
            })
        } else {
            None
        };
        if let Some(cursor_pos) = clicked_input_cursor {
            self.cursor_pos = cursor_pos.min(self.input.len());
            self.reset_tab_completion();
        }

        // Any left press drops the editable composer selection: a plain click
        // just places the caret, a double/triple click re-selects below, and a
        // press elsewhere starts a different (chat/side-pane) selection.
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            self.clear_input_selection();
            let clicks = if clicked_input_cursor.is_some() {
                self.input_selection_clicks.register(
                    std::time::Instant::now(),
                    mouse.column,
                    mouse.row,
                )
            } else {
                self.input_selection_clicks.reset();
                1
            };
            if clicks >= 2 {
                // Word/line selection keys off the character under the
                // pointer, not the nearest caret boundary the click placed.
                let pos = crate::tui::ui::copy_point_from_screen(mouse.column, mouse.row)
                    .and_then(|point| {
                        crate::tui::ui::input_byte_offset_for_copy_point(&self.input, point)
                    })
                    .unwrap_or(self.cursor_pos);
                if self.select_input_for_click(pos, clicks) {
                    // The composer selection owns this gesture; do not arm a
                    // competing copy-selection drag over the same text.
                    self.copy_selection_pending_anchor = None;
                    self.copy_selection_dragging = false;
                    self.copy_selection_anchor = None;
                    self.copy_selection_cursor = None;
                    finish_mouse_event!(false, "input_multi_click_select");
                }
            }
        }

        if let Some(scroll_only) = self.handle_copy_selection_mouse(mouse) {
            self.mirror_input_copy_selection(mouse.kind);
            finish_mouse_event!(scroll_only, "copy_selection");
        }

        if clicked_input_cursor.is_some() {
            finish_mouse_event!(false, "input_cursor_click");
        }

        if self.diagram_pane_dragging {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    if diagram_available {
                        self.diagram_pane_anim_start = None;
                        let is_side = matches!(
                            self.diagram_pane_position,
                            crate::config::DiagramPanePosition::Side
                        );
                        let new_ratio = if is_side {
                            if let (Some(messages_area), Some(diagram_area)) =
                                (current_messages_area, current_diagram_area)
                            {
                                let right_edge = diagram_area.x.saturating_add(diagram_area.width);
                                let total_width = right_edge.saturating_sub(messages_area.x);
                                let desired_width = right_edge.saturating_sub(mouse.column);
                                if desired_width == diagram_area.width || total_width == 0 {
                                    self.diagram_pane_ratio_target
                                } else {
                                    ((desired_width as u32 * 100) / total_width as u32) as u8
                                }
                            } else if terminal_width > 0 {
                                ((terminal_width.saturating_sub(mouse.column)) as u32 * 100
                                    / terminal_width as u32) as u8
                            } else {
                                self.diagram_pane_ratio_target
                            }
                        } else if !is_side && terminal_height > 0 {
                            (mouse.row as u32 * 100 / terminal_height as u32) as u8
                        } else {
                            self.diagram_pane_ratio_target
                        };
                        self.set_diagram_pane_ratio_immediate(new_ratio);
                    }
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.diagram_pane_dragging = false;
                }
                _ => {}
            }
            finish_mouse_event!(false, "diagram_dragging");
        }

        let mut handled_scroll = false;
        let mut immediate_redraw = false;
        if diagram_available
            && over_diagram
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::ScrollLeft
                    | MouseEventKind::ScrollRight
            )
        {
            if mouse.modifiers.contains(KeyModifiers::CONTROL) {
                match mouse.kind {
                    MouseEventKind::ScrollUp => self.adjust_diagram_zoom(10),
                    MouseEventKind::ScrollDown => self.adjust_diagram_zoom(-10),
                    _ => {}
                }
                self.set_diagram_focus(true);
                handled_scroll = true;
            } else {
                // Wheel input belongs to the pane under the pointer, even while
                // keyboard focus stays in chat. Do not fall through at pan limits.
                match mouse.kind {
                    MouseEventKind::ScrollUp => self.pan_diagram(0, -1),
                    MouseEventKind::ScrollDown => self.pan_diagram(0, 1),
                    MouseEventKind::ScrollLeft => self.pan_diagram(-1, 0),
                    MouseEventKind::ScrollRight => self.pan_diagram(1, 0),
                    _ => {}
                }
                handled_scroll = true;
            }
        }

        if !handled_scroll
            && over_diff_pane
            && self.diff_pane_visible()
            && matches!(
                mouse.kind,
                MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::ScrollLeft
                    | MouseEventKind::ScrollRight
            )
        {
            // Keep hover-scroll focus behavior for the shared right pane so users can keep typing
            // in chat while inspecting pinned content. But when the side panel is visible, redraw
            // immediately so scroll/pan feels responsive instead of waiting for the next tick.
            let side_panel_visible = self.side_panel.focused_page().is_some();
            if side_panel_visible && mouse.modifiers.contains(KeyModifiers::CONTROL) {
                match mouse.kind {
                    MouseEventKind::ScrollUp => self.adjust_side_panel_image_zoom(10),
                    MouseEventKind::ScrollDown => self.adjust_side_panel_image_zoom(-10),
                    _ => {}
                }
            } else {
                match mouse.kind {
                    MouseEventKind::ScrollUp => {
                        self.enqueue_mouse_scroll(MouseScrollTarget::SidePane, -1);
                    }
                    MouseEventKind::ScrollDown => {
                        self.enqueue_mouse_scroll(MouseScrollTarget::SidePane, 1);
                    }
                    MouseEventKind::ScrollLeft if self.side_panel.focused_page().is_some() => {
                        self.pan_diff_pane_x(-1);
                    }
                    MouseEventKind::ScrollRight if self.side_panel.focused_page().is_some() => {
                        self.pan_diff_pane_x(1);
                    }
                    _ => {}
                }
            }
            immediate_redraw = side_panel_visible;
            handled_scroll = true;
        }

        if handled_scroll {
            finish_mouse_event!(!immediate_redraw, "hovered_pane_scroll");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && let Some(hash) =
                crate::tui::ui::panel_image_preview::image_at(mouse.column, mouse.row)
        {
            self.panel_image_preview = Some(hash);
            crate::tui::mermaid::clear_image_state();
            finish_mouse_event!(false, "open_panel_image_preview");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && self.try_cycle_image_expand_at(mouse.column, mouse.row)
        {
            finish_mouse_event!(false, "cycle_image_expand");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && self.try_toggle_swarm_expand_at(mouse.column, mouse.row)
        {
            finish_mouse_event!(false, "toggle_swarm_expand");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && crate::tui::ui::visible_expand_edit_badge_at(mouse.column, mouse.row)
            && super::super::input::handle_expand_edit_badge_shortcut(self, 'e')
        {
            finish_mouse_event!(false, "expand_edit_badge_click");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && let Some(target) = crate::tui::ui::visible_copy_target_at(mouse.column, mouse.row)
        {
            let success = super::super::helpers::copy_to_clipboard(&target.content);
            self.record_copy_badge_key_press(target.key);
            self.record_copy_badge_feedback(target.key, success);
            if success {
                self.set_status_notice(target.copied_notice);
            } else {
                self.set_status_notice(format!("Failed to copy {}", target.kind_label));
            }
            finish_mouse_event!(false, "copy_badge_click");
        }

        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left))
            && self.try_open_link_at(mouse.column, mouse.row)
        {
            finish_mouse_event!(false, "open_link");
        }

        if mouse.modifiers.contains(KeyModifiers::CONTROL)
            && let Some(direction) = match mouse.kind {
                MouseEventKind::ScrollUp => Some(1),
                MouseEventKind::ScrollDown => Some(-1),
                _ => None,
            }
            && self.try_zoom_inline_image_at(mouse.column, mouse.row, direction)
        {
            finish_mouse_event!(false, "inline_image_zoom");
        }

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.enqueue_mouse_scroll(MouseScrollTarget::Chat, -1);
                finish_mouse_event!(false, "chat_scroll_up");
            }
            MouseEventKind::ScrollDown => {
                self.enqueue_mouse_scroll(MouseScrollTarget::Chat, 1);
                finish_mouse_event!(false, "chat_scroll_down");
            }
            _ => {
                finish_mouse_event!(false, "unhandled_non_scroll");
            }
        }
    }
}
