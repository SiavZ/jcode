// Purpose: Choose transcript aspect ratios and convert pixel dimensions to bounded placeholder cells.
// Invariants: Prefer pinned-pane geometry and quantize transcript ratios to limit resize churn.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/geometry.rs
// └── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// └── crates/jcode-tui/src/tui/ui/draw_frame/transcript_prep.rs
use super::*;

/// Minimum placeholder height for an inline-fit image or diagram.
pub const INLINE_FIT_MIN_ROWS: u16 = 3;

/// Row cap for mermaid diagrams embedded inline in the transcript. Generous so
/// diagrams keep near-natural (readable) size, but bounded below Kitty's
/// virtual-placement row limit (296 diacritic slots) so stable-fit rendering
/// keeps working.
pub const INLINE_DIAGRAM_MAX_ROWS: u16 = 200;

/// Rows assumed consumed by non-transcript chrome (status line, input box,
/// hint line, spacing) when converting the chat column height into a
/// readable-height budget for the inline aspect goal.
const INLINE_ASPECT_CHROME_ROWS: u16 = 4;

/// Coarse quantization step for the inline transcript aspect goal. Per-mille
/// bucketing alone would mint a new render (and a new on-disk cache entry)
/// for nearly every one-cell terminal resize; snapping the goal to 0.25-wide
/// steps keeps resize jitter from re-rendering diagrams constantly.
const INLINE_ASPECT_QUANT_STEP: f32 = 0.25;

/// Never request an aspect goal taller (narrower) than the 4:3 sizing
/// default: `calculate_render_size` only adjusts height from width, so a
/// portrait goal in a narrow terminal would just produce a taller render
/// than today's default behavior.
const INLINE_ASPECT_MIN: f32 = 4.0 / 3.0;

/// Cap on how flat an inline aspect goal can get in very wide, short
/// terminals; beyond this the layout goal stops improving readability.
const INLINE_ASPECT_MAX: f32 = 6.0;

/// Best-effort aspect-ratio goal (width / height) for mermaid diagrams
/// rendered inline in the chat transcript, so a wide terminal asks the
/// renderer for a landscape layout that fits a visible-viewport height
/// budget instead of the tall 4:3 default.
///
/// The goal is optional and advisory: the renderer fits the diagram's
/// natural aspect toward it but may not hit it. Returns `None` when font or
/// terminal geometry is unknown (no picker), preserving today's behavior.
pub fn inline_transcript_aspect_goal_with_font(
    chat_width: u16,
    chat_height: u16,
    font_size: Option<(u16, u16)>,
) -> Option<f32> {
    let (cell_w, cell_h) = font_size?;
    if chat_width == 0 || chat_height == 0 {
        return None;
    }
    // Mirror inline_fit_geometry: the border bar + padding take 2 cells.
    let avail_cells = chat_width.saturating_sub(2).max(1);
    let width_px = avail_cells as f32 * cell_w.max(1) as f32;
    let goal_rows = chat_height
        .saturating_sub(INLINE_ASPECT_CHROME_ROWS)
        .clamp(INLINE_FIT_MIN_ROWS, INLINE_DIAGRAM_MAX_ROWS);
    let height_px = goal_rows as f32 * cell_h.max(1) as f32;
    let raw = (width_px / height_px).clamp(INLINE_ASPECT_MIN, INLINE_ASPECT_MAX);
    let quantized = (raw / INLINE_ASPECT_QUANT_STEP).round() * INLINE_ASPECT_QUANT_STEP;
    Some(quantized.clamp(INLINE_ASPECT_MIN, INLINE_ASPECT_MAX))
}

/// [`inline_transcript_aspect_goal_with_font`] using the global picker's font
/// size. Without a picker (no image protocol) inline diagrams render as text
/// placeholders anyway, so no goal is produced.
pub fn inline_transcript_aspect_goal(chat_width: u16, chat_height: u16) -> Option<f32> {
    inline_transcript_aspect_goal_with_font(chat_width, chat_height, get_font_size())
}

/// Aspect profile for transcript renders: an explicit pinned-pane aspect
/// always wins (inline and pane then share one cached PNG); otherwise fall
/// back to the terminal-friendly inline goal.
pub fn transcript_preferred_aspect_ratio_with_font(
    pinned_pane_aspect: Option<f32>,
    chat_width: u16,
    chat_height: u16,
    font_size: Option<(u16, u16)>,
) -> Option<f32> {
    pinned_pane_aspect
        .or_else(|| inline_transcript_aspect_goal_with_font(chat_width, chat_height, font_size))
}

/// [`transcript_preferred_aspect_ratio_with_font`] using the global picker's
/// font size.
pub fn transcript_preferred_aspect_ratio(
    pinned_pane_aspect: Option<f32>,
    chat_width: u16,
    chat_height: u16,
) -> Option<f32> {
    transcript_preferred_aspect_ratio_with_font(
        pinned_pane_aspect,
        chat_width,
        chat_height,
        get_font_size(),
    )
}

/// Compute `(rows, cols)` for an image/diagram scaled to fit `chat_width`
/// cells wide (including the 2-cell left border) and at most `cap_rows` tall,
/// preserving aspect ratio. This is the single source of placeholder geometry
/// for the inline-fit pipeline: prepare-time placeholders and the draw-time
/// scale use the same math so borders and labels hug the rendered pixels.
pub fn inline_fit_geometry(width: u32, height: u32, chat_width: u16, cap_rows: u16) -> (u16, u16) {
    inline_fit_geometry_impl(width, height, chat_width, cap_rows, false)
}

/// Expanded inline geometry may grow beyond the source's native pixel size.
/// This matters especially for Mermaid renders, whose cached PNG can be smaller
/// than the terminal pane: changing only the row cap would otherwise update the
/// UI state and toast while leaving the displayed diagram exactly the same size.
pub fn inline_fit_geometry_upscaled(
    width: u32,
    height: u32,
    chat_width: u16,
    cap_rows: u16,
) -> (u16, u16) {
    inline_fit_geometry_impl(width, height, chat_width, cap_rows, true)
}

fn inline_fit_geometry_impl(
    width: u32,
    height: u32,
    chat_width: u16,
    cap_rows: u16,
    allow_upscale: bool,
) -> (u16, u16) {
    if width == 0 || height == 0 {
        return (INLINE_FIT_MIN_ROWS, chat_width.min(2));
    }
    let (cell_w, cell_h) = get_font_size().unwrap_or((8, 16));
    let cell_w = cell_w.max(1) as u32;
    let cell_h = cell_h.max(1) as u32;

    // Available width in pixels (border bar + padding take 2 cells, matching
    // the renderer's BORDER_WIDTH).
    let avail_cells = chat_width.saturating_sub(2).max(1) as u32;
    let avail_px = avail_cells * cell_w;

    let cap_rows_u32 = (cap_rows as u32).max(INLINE_FIT_MIN_ROWS as u32);
    let cap_px = cap_rows_u32 * cell_h;

    // Scale to fit *both* the width and the row cap, preserving aspect ratio,
    // exactly like the draw-time fit does.
    let scale_num_w = if allow_upscale {
        avail_px
    } else {
        avail_px.min(width)
    };
    let scaled_h_by_w = height.saturating_mul(scale_num_w) / width.max(1);
    let (final_w_px, final_h_px) = if scaled_h_by_w <= cap_px {
        (scale_num_w, scaled_h_by_w)
    } else {
        // Height-bound: shrink further so the height fits the cap.
        let w = width.saturating_mul(cap_px) / height.max(1);
        (w.min(avail_px).max(1), cap_px)
    };

    let rows = final_h_px
        .max(1)
        .div_ceil(cell_h)
        .max(INLINE_FIT_MIN_ROWS as u32) as u16;
    let cols = (final_w_px.max(1).div_ceil(cell_w) as u16)
        .saturating_add(2)
        .min(chat_width);
    (
        rows.min(cap_rows_u32.min(u16::MAX as u32) as u16)
            .max(INLINE_FIT_MIN_ROWS),
        cols,
    )
}
