// Purpose: Convert captured debug geometry into ratatui rectangles and expose shared hit testing.
// Invariants: Copy both origin coordinates and dimensions without scaling.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui-render/src/layout.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/layout_utils.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench/scroll.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/navigation_trace.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/ui_input/cursor_movement.rs
use super::visual_debug::RectCapture;
pub(crate) use jcode_tui_render::layout::{parse_area_spec, point_in_rect, rect_contains};
use ratatui::layout::Rect;

pub(crate) fn rect_from_capture(rect: RectCapture) -> Rect {
    Rect {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_from_capture_copies_all_fields() {
        let rect = rect_from_capture(RectCapture {
            x: 3,
            y: 5,
            width: 8,
            height: 13,
        });

        assert_eq!(rect, Rect::new(3, 5, 8, 13));
    }
}
