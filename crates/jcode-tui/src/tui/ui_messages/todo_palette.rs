// Purpose: Define the semantic colors of todo cards.
// Invariants: Cool colors show structure and state. Amber marks priority and blocked work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-base/src/todo.rs
// └── crates/jcode-tui-style/src/color.rs
use super::*;

// Todo cards sit directly on the terminal background, so the global
// `dim_color()` (RGB 80) is too faint for meaningful metadata. Keep a compact
// semantic palette here: cool colors describe structure/state, while amber is
// reserved for priority and blocked work.
pub(super) fn todo_group_color() -> Color {
    rgb(190, 165, 235)
}

pub(super) fn todo_label_color() -> Color {
    rgb(145, 155, 175)
}

pub(super) fn todo_meta_color() -> Color {
    rgb(155, 165, 180)
}

pub(super) fn todo_score_color() -> Color {
    rgb(105, 205, 165)
}

pub(super) fn todo_warning_color() -> Color {
    rgb(225, 180, 80)
}

pub(super) fn todo_failure_color() -> Color {
    rgb(225, 105, 105)
}

pub(super) fn todo_confidence_color() -> Color {
    rgb(135, 155, 180)
}

pub(crate) fn todo_border_color() -> Color {
    rgb(130, 115, 175)
}

pub(super) fn delivery_color(state: crate::todo::DeliveryState) -> Color {
    match state {
        crate::todo::DeliveryState::Undelivered => todo_failure_color(),
        crate::todo::DeliveryState::PartiallyDelivered => todo_warning_color(),
        crate::todo::DeliveryState::Delivered => todo_score_color(),
    }
}
