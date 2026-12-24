// Purpose: Describe pane-specific copy endpoints, ranges and status for chat, side pane and input.
// Invariants: Retain the pane alongside absolute line and column and keep the three labels distinct.
// Outbound module/file tree:
// crates/jcode-tui-core/src/copy_selection.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/keys.rs
// ├── crates/jcode-tui/src/tui/app/copy_selection/mouse.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_text.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_presentation.rs
// ├── crates/jcode-tui/src/tui/ui/click_targets.rs
// ├── crates/jcode-tui/src/tui/ui/copy_queries.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection/frame_chrome.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection/tests.rs
// ├── crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_input/composer_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// └── crates/jcode-tui/src/tui/ui_viewport/line_effects.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopySelectionPane {
    Chat,
    SidePane,
    /// The prompt composer (input box) where the user types the next message.
    Input,
}

impl CopySelectionPane {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::SidePane => "Side pane",
            Self::Input => "Input",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopySelectionPoint {
    pub pane: CopySelectionPane,
    pub abs_line: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopySelectionRange {
    pub start: CopySelectionPoint,
    pub end: CopySelectionPoint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopySelectionStatus {
    pub pane: CopySelectionPane,
    pub has_action: bool,
    pub selected_chars: usize,
    pub selected_lines: usize,
    pub dragging: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_labels_match_ui_copy() {
        assert_eq!(CopySelectionPane::Chat.label(), "Chat");
        assert_eq!(CopySelectionPane::SidePane.label(), "Side pane");
        assert_eq!(CopySelectionPane::Input.label(), "Input");
    }
}
