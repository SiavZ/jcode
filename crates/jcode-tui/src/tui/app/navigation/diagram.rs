// Purpose: Cycle, resize, zoom, reposition and open diagrams and toggle inline images.
// Invariants: Clamp pane ratios and refresh geometry when pane size or orientation changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/navigation/panels.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/ui_prefs.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/image_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation/targets.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// └── crates/jcode-tui/src/tui/app/tui_state.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn cycle_diagram(&mut self, direction: i32) {
        let diagrams = crate::tui::mermaid::get_active_diagrams();
        let count = diagrams.len();
        if count == 0 {
            return;
        }
        let current = self.diagram_index.min(count - 1);
        let next = if direction < 0 {
            if current == 0 { count - 1 } else { current - 1 }
        } else if current + 1 >= count {
            0
        } else {
            current + 1
        };
        self.diagram_index = next;
        self.reset_diagram_view_to_fit();
        self.last_visible_diagram_hash = diagrams.get(next).map(|diagram| diagram.hash);
        self.set_status_notice(format!("Diagram {}/{}", next + 1, count));
    }

    pub(in crate::tui::app) fn pan_diagram(&mut self, dx: i32, dy: i32) {
        self.diagram_scroll_x = (self.diagram_scroll_x + dx).max(0);
        self.diagram_scroll_y = (self.diagram_scroll_y + dy).max(0);
    }

    pub(in crate::tui::app) const DIAGRAM_PANE_ANIM_DURATION: f32 = 0.15;

    fn diagram_pane_ratio_limits(&self) -> (u8, u8) {
        match self.diagram_pane_position {
            crate::config::DiagramPanePosition::Side => (25, 100),
            crate::config::DiagramPanePosition::Top => (20, 100),
        }
    }

    fn set_diagram_pane_ratio(&mut self, next: i16, animate: bool, announce: bool) {
        let (min_ratio, max_ratio) = self.diagram_pane_ratio_limits();
        let next = next.clamp(min_ratio as i16, max_ratio as i16) as u8;
        let current_target = self.diagram_pane_ratio_target;
        if next == current_target {
            if !animate {
                self.diagram_pane_ratio = next;
                self.diagram_pane_ratio_from = next;
                self.diagram_pane_anim_start = None;
            }
            return;
        }

        if animate {
            self.diagram_pane_ratio_from = self.animated_diagram_pane_ratio();
            self.diagram_pane_ratio_target = next;
            self.diagram_pane_anim_start = Some(Instant::now());
        } else {
            self.diagram_pane_ratio = next;
            self.diagram_pane_ratio_from = next;
            self.diagram_pane_ratio_target = next;
            self.diagram_pane_anim_start = None;
        }

        self.handle_diagram_geometry_change();

        if announce {
            self.set_status_notice(format!("Diagram pane: {}%", next));
        }
    }

    pub(in crate::tui::app) fn animated_diagram_pane_ratio(&self) -> u8 {
        let Some(start) = self.diagram_pane_anim_start else {
            return self.diagram_pane_ratio_target;
        };
        let elapsed = start.elapsed().as_secs_f32();
        let t = (elapsed / Self::DIAGRAM_PANE_ANIM_DURATION).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let from = self.diagram_pane_ratio_from as f32;
        let to = self.diagram_pane_ratio_target as f32;
        (from + (to - from) * t).round() as u8
    }

    pub(in crate::tui::app) fn adjust_diagram_pane_ratio(&mut self, delta: i8) {
        let next = self.diagram_pane_ratio_target as i16 + delta as i16;
        self.diagram_pane_ratio_user_adjusted = true;
        self.set_diagram_pane_ratio(next, true, true);
    }

    pub(in crate::tui::app) fn set_diagram_pane_ratio_immediate(&mut self, next: u8) {
        self.diagram_pane_ratio_user_adjusted = true;
        self.set_diagram_pane_ratio(next as i16, false, false);
    }

    pub(in crate::tui::app) fn set_side_panel_ratio_preset(&mut self, next: u8) {
        self.set_diagram_pane_ratio(next as i16, false, false);
        self.set_status_notice(format!("Side panel: {}%", self.diagram_pane_ratio_target));
    }

    /// Toggle whether inline transcript images render expanded or as
    /// collapsed label stubs. Persisted so the choice survives restarts and
    /// session resumes.
    pub(in crate::tui::app) fn toggle_inline_images(&mut self) {
        self.inline_images_visible = !self.inline_images_visible;
        super::super::ui_prefs::save_inline_images_visible(self.inline_images_visible);
        self.set_status_notice(if self.inline_images_visible {
            "Inline images: ON".to_string()
        } else {
            let alt = jcode_tui_core::keybind::alt_chord("Shift+I");
            format!("Inline images: hidden ({alt} to show)")
        });
    }

    /// Toggle the per-image inline expand level (Fit <-> Large) for
    /// `image_id`. Bumps `expanded_images_version` so the body/full-prep
    /// caches rebuild with the new placeholder geometry. Returns the new level.
    pub(in crate::tui::app) fn cycle_image_expand(
        &mut self,
        image_id: u64,
    ) -> crate::tui::ui::inline_image_ui::ImageExpandLevel {
        use crate::tui::ui::inline_image_ui::ImageExpandLevel;
        let current = self
            .expanded_images
            .get(&image_id)
            .copied()
            .unwrap_or_default();
        let mut next = ImageExpandLevel::from_index(
            crate::tui::mermaid::next_distinct_mermaid_inline_level(image_id, current as u8),
        );
        // Fit is also the default collapsed state for tool images. Even a
        // width-bound image with identical size caps must be able to open.
        if current == ImageExpandLevel::Fit && next == ImageExpandLevel::Fit {
            next = ImageExpandLevel::Large;
        }
        if matches!(next, ImageExpandLevel::Fit) {
            self.expanded_images.remove(&image_id);
        } else {
            self.expanded_images.insert(image_id, next);
        }
        self.expanded_images_version = self.expanded_images_version.wrapping_add(1);
        let status = match next {
            ImageExpandLevel::Fit => "Image size: fit",
            ImageExpandLevel::Large => "Image size: large",
            ImageExpandLevel::Full => "Image size: full",
        };
        self.set_status_notice(status);
        next
    }

    pub(in crate::tui::app) fn handle_side_command(&mut self, input: &str) -> bool {
        let mut words = input.split_whitespace();
        if words.next() != Some("/side") {
            return false;
        }
        let arg = words.next().unwrap_or_default();
        if words.next().is_some() {
            self.set_status_notice("Usage: /side [on|off]");
            return true;
        }
        match arg {
            "off" => self.dismiss_side_panel(),
            "on" if self.side_panel.focused_page().is_some() => {}
            "" if self.side_panel.focused_page().is_some() => self.dismiss_side_panel(),
            "" | "on" => self.toggle_side_panel(),
            _ => self.set_status_notice("Usage: /side [on|off]"),
        }
        true
    }

    pub(in crate::tui::app) fn adjust_diagram_zoom(&mut self, delta: i8) {
        let next = (self.diagram_zoom as i16 + delta as i16).clamp(50, 200) as u8;
        if next != self.diagram_zoom {
            self.diagram_zoom = next;
            self.set_status_notice(format!("Diagram zoom: {}%", next));
        }
    }

    pub(in crate::tui::app) fn toggle_diagram_pane(&mut self) {
        if self.diagram_mode != crate::config::DiagramDisplayMode::Pinned {
            self.diagram_mode = crate::config::DiagramDisplayMode::Pinned;
        }
        crate::tui::markdown::set_diagram_mode_override(Some(self.diagram_mode));
        self.diagram_pane_enabled = !self.diagram_pane_enabled;
        if !self.diagram_pane_enabled {
            self.diagram_focus = false;
        }
        let status = if self.diagram_pane_enabled {
            "Diagram pane: ON"
        } else {
            "Diagram pane: OFF"
        };
        self.set_status_notice(status);
    }

    pub(in crate::tui::app) fn toggle_diagram_pane_position(&mut self) {
        use crate::config::DiagramPanePosition;
        self.diagram_pane_position = match self.diagram_pane_position {
            DiagramPanePosition::Side => DiagramPanePosition::Top,
            DiagramPanePosition::Top => DiagramPanePosition::Side,
        };
        let (min_ratio, max_ratio) = self.diagram_pane_ratio_limits();
        self.diagram_pane_ratio_target = self.diagram_pane_ratio_target.clamp(min_ratio, max_ratio);
        self.diagram_pane_ratio = self.diagram_pane_ratio_target;
        self.diagram_pane_ratio_from = self.diagram_pane_ratio_target;
        self.diagram_pane_anim_start = None;
        self.handle_diagram_geometry_change();
        let label = match self.diagram_pane_position {
            DiagramPanePosition::Side => "side",
            DiagramPanePosition::Top => "top",
        };
        self.set_status_notice(format!("Diagram pane: {}", label));
    }

    pub(in crate::tui::app) fn pop_out_diagram(&mut self) {
        let diagrams = crate::tui::mermaid::get_active_diagrams();
        let total = diagrams.len();
        if total == 0 {
            self.set_status_notice("No diagrams to open");
            return;
        }
        let index = self.diagram_index.min(total - 1);
        let diagram = &diagrams[index];
        if let Some(path) = crate::tui::mermaid::get_cached_path(diagram.hash) {
            if path.exists() {
                match super::super::helpers::open_path_or_url_detached(&path) {
                    Ok(_) => self.set_status_notice(format!(
                        "Opened diagram {}/{} in viewer",
                        index + 1,
                        total
                    )),
                    Err(e) => self.set_status_notice(format!("Failed to open: {}", e)),
                }
            } else {
                self.set_status_notice("Diagram image not found on disk");
            }
        } else {
            self.set_status_notice("Diagram not cached");
        }
    }

    pub(in crate::tui::app) fn handle_diagram_ctrl_key(
        &mut self,
        code: KeyCode,
        diagram_available: bool,
    ) -> bool {
        if diagram_available {
            match code {
                KeyCode::Left => {
                    if !self.diagram_focus {
                        return false;
                    }
                    self.cycle_diagram(-1);
                    return true;
                }
                KeyCode::Right => {
                    if !self.diagram_focus {
                        return false;
                    }
                    self.cycle_diagram(1);
                    return true;
                }
                KeyCode::Char('h') => {
                    if !self.diagram_focus {
                        return false;
                    }
                    self.set_diagram_focus(false);
                    return true;
                }
                KeyCode::Char('l') => {
                    self.set_diagram_focus(true);
                    return true;
                }
                _ => {}
            }
        }
        if self.diff_pane_visible() {
            match code {
                KeyCode::Char('l') => {
                    self.set_diff_pane_focus(true);
                    return true;
                }
                KeyCode::Char('h') => {
                    self.set_diff_pane_focus(false);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    pub(in crate::tui::app) fn ctrl_prompt_rank(
        code: &KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<usize> {
        if !modifiers.contains(KeyModifiers::CONTROL)
            || modifiers.contains(KeyModifiers::ALT)
            || modifiers.contains(KeyModifiers::SHIFT)
        {
            return None;
        }
        match code {
            KeyCode::Char(c) if ('5'..='9').contains(c) => Some((*c as u8 - b'0') as usize),
            _ => None,
        }
    }

    pub(in crate::tui::app) fn ctrl_side_panel_ratio_preset(
        code: &KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<u8> {
        if !modifiers.contains(KeyModifiers::CONTROL)
            || modifiers.contains(KeyModifiers::ALT)
            || modifiers.contains(KeyModifiers::SHIFT)
        {
            return None;
        }
        match code {
            KeyCode::Char('1') => Some(25),
            KeyCode::Char('2') => Some(50),
            KeyCode::Char('3') => Some(75),
            KeyCode::Char('4') => Some(100),
            _ => None,
        }
    }

    pub(in crate::tui::app) fn handle_diagram_focus_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        diagram_available: bool,
    ) -> bool {
        if !diagram_available || !self.diagram_focus || modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }

        match code {
            KeyCode::Char('h') | KeyCode::Left => self.pan_diagram(-4, 0),
            KeyCode::Char('l') | KeyCode::Right => self.pan_diagram(4, 0),
            KeyCode::Char('k') | KeyCode::Up => self.pan_diagram(0, -3),
            KeyCode::Char('j') | KeyCode::Down => self.pan_diagram(0, 3),
            KeyCode::Char('+') | KeyCode::Char('=') => self.adjust_diagram_pane_ratio(5),
            KeyCode::Char('-') | KeyCode::Char('_') => self.adjust_diagram_pane_ratio(-5),
            KeyCode::Char(']') => self.adjust_diagram_zoom(10),
            KeyCode::Char('[') => self.adjust_diagram_zoom(-10),
            KeyCode::Char('o') => self.pop_out_diagram(),
            KeyCode::Esc => {
                self.set_diagram_focus(false);
            }
            _ => {}
        }

        true
    }
}
