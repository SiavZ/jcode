// Purpose: Map copy-mode keys to cursor movement, selection, copying and exit.
// Invariants: Move by display-width boundaries, keep the goal column across vertical moves and extend only while Shift is held.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── external: crossterm [runtime]
// └── external: unicode-width [runtime]
use super::*;

impl App {
    fn display_col_to_prev_boundary(text: &str, current: usize) -> usize {
        let mut width = 0usize;
        let mut prev = 0usize;
        for ch in text.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if width >= current {
                break;
            }
            prev = width;
            width = width.saturating_add(ch_width);
        }
        prev
    }

    fn display_col_to_next_boundary(text: &str, current: usize) -> usize {
        let mut width = 0usize;
        for ch in text.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            let next = width.saturating_add(ch_width);
            if width >= current {
                return next;
            }
            if next > current {
                return next;
            }
            width = next;
        }
        UnicodeWidthStr::width(text)
    }

    fn move_copy_selection_horizontally(&mut self, direction: i32, extend: bool) -> bool {
        let Some(mut point) = self.default_copy_point() else {
            return false;
        };
        let Some(text) = Self::line_text(point.pane, point.abs_line) else {
            return false;
        };
        point.column = if direction < 0 {
            Self::display_col_to_prev_boundary(&text, point.column)
        } else {
            Self::display_col_to_next_boundary(&text, point.column)
        };
        self.update_selection_with_point(point, extend);
        true
    }

    fn move_copy_selection_vertically(&mut self, delta: i32, extend: bool) -> bool {
        let Some(mut point) = self.default_copy_point() else {
            return false;
        };
        let Some(line_count) = Self::line_count(point.pane) else {
            return false;
        };
        if line_count == 0 {
            return false;
        }
        let goal = self.copy_selection_goal_column.unwrap_or(point.column);
        let next_line =
            (point.abs_line as i32 + delta).clamp(0, line_count.saturating_sub(1) as i32) as usize;
        point.abs_line = next_line;
        point.column = goal.min(Self::line_width(point.pane, next_line).unwrap_or(0));
        self.update_selection_with_point(point, extend);
        true
    }

    fn move_copy_selection_to_line_edge(&mut self, end: bool, extend: bool) -> bool {
        let Some(mut point) = self.default_copy_point() else {
            return false;
        };
        point.column = if end {
            Self::line_width(point.pane, point.abs_line).unwrap_or(0)
        } else {
            0
        };
        self.update_selection_with_point(point, extend);
        true
    }

    fn move_copy_selection_to_document_edge(&mut self, end: bool, extend: bool) -> bool {
        let pane = self
            .default_copy_point()
            .map(|point| point.pane)
            .unwrap_or_else(|| self.preferred_copy_pane());
        let Some(line_count) = Self::line_count(pane) else {
            return false;
        };
        if line_count == 0 {
            return false;
        }
        let abs_line = if end { line_count - 1 } else { 0 };
        let point = crate::tui::CopySelectionPoint {
            pane,
            abs_line,
            column: if end {
                Self::line_width(pane, abs_line).unwrap_or(0)
            } else {
                0
            },
        };
        self.update_selection_with_point(point, extend);
        true
    }

    pub(in crate::tui::app) fn handle_copy_selection_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        let extend = modifiers.contains(KeyModifiers::SHIFT);
        match code {
            KeyCode::Esc => {
                self.exit_copy_selection_mode();
                true
            }
            KeyCode::Char('a') if modifiers.contains(KeyModifiers::CONTROL) => {
                self.copy_chat_viewport_context_to_clipboard();
                true
            }
            KeyCode::Enter => {
                self.copy_current_selection_to_clipboard();
                true
            }
            KeyCode::Char('y') | KeyCode::Char('c') => {
                self.copy_current_selection_to_clipboard();
                true
            }
            KeyCode::Char('a') if !modifiers.contains(KeyModifiers::CONTROL) => {
                self.select_all_in_copy_mode();
                true
            }
            KeyCode::Left | KeyCode::Char('h') => self.move_copy_selection_horizontally(-1, extend),
            KeyCode::Right | KeyCode::Char('l') => self.move_copy_selection_horizontally(1, extend),
            KeyCode::Up | KeyCode::Char('k') => self.move_copy_selection_vertically(-1, extend),
            KeyCode::Down | KeyCode::Char('j') => self.move_copy_selection_vertically(1, extend),
            KeyCode::PageUp => self.move_copy_selection_vertically(-10, extend),
            KeyCode::PageDown => self.move_copy_selection_vertically(10, extend),
            KeyCode::Home => self.move_copy_selection_to_line_edge(false, extend),
            KeyCode::End => self.move_copy_selection_to_line_edge(true, extend),
            KeyCode::Char('g') => self.move_copy_selection_to_document_edge(false, extend),
            KeyCode::Char('G') => self.move_copy_selection_to_document_edge(true, extend),
            _ => false,
        }
    }
}
