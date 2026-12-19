// Purpose: Clip border cells, guard stateful protocol draws and clear stale image regions.
// Invariants: Restrict cleanup to the buffer intersection and recover from a protocol panic without leaving stale pixels.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── crates/jcode-tui-mermaid/src/hooks.rs
// ├── crates/jcode-tui-mermaid/src/image_state.rs
// ├── crates/jcode-tui-mermaid/src/metrics.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── external: ratatui [runtime]
// └── external: ratatui-image [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/widget_draw.rs
// ├── crates/jcode-tui-mermaid/src/debug.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/pinned_viewport.rs
// └── crates/jcode-tui-mermaid/src/widget_fit.rs
use super::*;

/// Border width for mermaid diagrams (left bar + space)
pub(super) const BORDER_WIDTH: u16 = 2;

fn rect_contains_point(rect: Rect, x: u16, y: u16) -> bool {
    let right = rect.x.saturating_add(rect.width);
    let bottom = rect.y.saturating_add(rect.height);
    x >= rect.x && x < right && y >= rect.y && y < bottom
}

fn set_cell_if_visible(buf: &mut Buffer, x: u16, y: u16, ch: char, style: Option<Style>) {
    let bounds = *buf.area();
    if !rect_contains_point(bounds, x, y) {
        return;
    }
    let cell = &mut buf[(x, y)];
    cell.set_char(ch);
    if let Some(style) = style {
        cell.set_style(style);
    }
}

pub(super) fn draw_left_border(buf: &mut Buffer, area: Rect) {
    let clamped = area.intersection(*buf.area());
    if clamped.width == 0 || clamped.height == 0 {
        return;
    }
    let border_style = Style::default().fg(rgb(100, 100, 100)); // DIM_COLOR
    let y_end = clamped.y.saturating_add(clamped.height);
    for row in clamped.y..y_end {
        set_cell_if_visible(buf, clamped.x, row, '│', Some(border_style));
        if clamped.width > 1 {
            let spacer_x = clamped.x.saturating_add(1);
            set_cell_if_visible(buf, spacer_x, row, ' ', None);
        }
    }
}

pub(super) fn render_stateful_image_safe(
    hash: u64,
    area: Rect,
    buf: &mut Buffer,
    protocol: &mut StatefulProtocol,
    resize: Resize,
) -> bool {
    let widget = StatefulImage::default().resize(resize);
    match panic::catch_unwind(panic::AssertUnwindSafe(|| {
        widget.render(area, buf, protocol);
    })) {
        Ok(()) => true,
        Err(payload) => {
            crate::log_warn(&format!(
                "Recovered image render panic for diagram {:016x}: {}",
                hash,
                crate::panic_payload_to_string(payload.as_ref())
            ));
            clear_image_area(area, buf);
            false
        }
    }
}

/// Draw a rounded left border that hugs the image's real extent: `╭` on the
/// image's first row, `╰` on its last, `│` between. Rows of the placeholder
/// below the image (when the estimate was taller than the fitted image) get no
/// border at all, so the line never extends past the picture.
pub(super) fn draw_fitted_left_border(
    buf: &mut Buffer,
    area: Rect,
    skip_rows: u16,
    full_rows: u16,
) {
    let clamped = area.intersection(*buf.area());
    if clamped.width == 0 || clamped.height == 0 || full_rows == 0 {
        return;
    }
    let visible = clamped.height.min(full_rows.saturating_sub(skip_rows));
    let border_style = Style::default().fg(rgb(100, 100, 100)); // DIM_COLOR
    for row in 0..visible {
        let global_row = skip_rows.saturating_add(row);
        let ch = match (global_row == 0, global_row + 1 >= full_rows) {
            (true, true) => '╶',
            (true, false) => '╭',
            (false, true) => '╰',
            (false, false) => '│',
        };
        let y = clamped.y + row;
        set_cell_if_visible(buf, clamped.x, y, ch, Some(border_style));
        if clamped.width > 1 {
            set_cell_if_visible(buf, clamped.x.saturating_add(1), y, ' ', None);
        }
    }
}

/// Clear an area that previously had an image (removes stale terminal graphics)
/// This is called when an image's marker scrolls off-screen but its area still overlaps
/// the visible region - we need to explicitly clear the terminal graphics layer.
pub(super) fn clear_image_area(area: Rect, buf: &mut Buffer) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let clamped = area.intersection(*buf.area());
    if clamped.width == 0 || clamped.height == 0 {
        return;
    }
    if let Ok(mut dbg) = MERMAID_DEBUG.lock() {
        dbg.stats.clear_operations += 1;
    }
    jcode_tui_workspace::color_support::clear_buf(clamped, buf);
}

/// Invalidate last render state for a hash (call when content changes)
pub fn invalidate_render_state(hash: u64) {
    if let Ok(mut last_render) = LAST_RENDER.lock() {
        last_render.remove(&hash);
    }
}
