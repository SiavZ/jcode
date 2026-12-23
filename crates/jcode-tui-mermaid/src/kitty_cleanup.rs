// Purpose: Drain deferred Kitty deletion sequences and release cached image state on exit.
// Invariants: Preserve visible cell text when attaching cleanup and leave empty buffers untouched.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/kitty_state.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_viewport.rs
// ├── crates/jcode-tui-mermaid/src/source_cache.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/examples/image_lifecycle.rs
// ├── crates/jcode-tui-mermaid/src/benchmarks.rs
// ├── crates/jcode-tui-mermaid/src/kitty_viewport_leak_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_kitty_classic_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// └── crates/jcode-tui/src/tui/ui/idle_caches.rs
use super::*;

/// Take terminal control sequences that delete Kitty image allocations evicted
/// from the in-process caches. Exposed for TUI teardown, where there may be no
/// later frame in which an image widget can carry the deferred cleanup.
pub fn take_terminal_image_cleanup_payload() -> String {
    let mut payload = kitty_classic::take_placement_cleanup();
    payload.push_str(&take_kitty_delete_payloads());
    payload
}

/// Attach pending Kitty deletion commands to the first cell of an ordinary TUI
/// frame. Escape sequences are zero-width, so preserving the original symbol
/// keeps the rendered frame visually unchanged even when no image remains.
pub fn render_pending_terminal_image_cleanup(buf: &mut Buffer) -> bool {
    let area = *buf.area();
    if area.width == 0 || area.height == 0 {
        return false;
    }
    let payload = take_terminal_image_cleanup_payload();
    if payload.is_empty() {
        return false;
    }
    let Some(cell) = buf.cell_mut((area.left(), area.top())) else {
        return false;
    };
    let existing = cell.symbol().to_string();
    let mut symbol = String::with_capacity(payload.len() + existing.len());
    symbol.push_str(&payload);
    symbol.push_str(&existing);
    cell.set_symbol(&symbol);
    true
}

/// Clear image state (call on app exit to free memory)
pub fn clear_image_state() {
    kitty_classic::clear_placements();
    if let Ok(mut state) = IMAGE_STATE.lock() {
        state.clear();
    }
    if let Ok(mut source) = SOURCE_CACHE.lock() {
        source.clear();
    }
    if let Ok(mut fitted) = FITTED_SOURCE_CACHE.lock() {
        fitted.clear();
    }
    if let Ok(mut kitty) = KITTY_VIEWPORT_STATE.lock() {
        kitty.clear();
    }
    if let Ok(mut last) = LAST_RENDER.lock() {
        last.clear();
    }
}
