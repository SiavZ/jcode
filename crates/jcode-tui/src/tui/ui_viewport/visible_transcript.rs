// Purpose: Hold the geometry the viewport drawing stages share, and compute the free margins of visible rows.
// Invariants: The view is read only and valid for one frame.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/visible_transcript.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// Geometry of the transcript rows on screen, shared by the drawing stages of
/// one `draw_messages` call.
#[derive(Clone, Copy)]
pub(super) struct VisibleTranscript<'a> {
    pub(super) app: &'a dyn TuiState,
    pub(super) prepared: &'a Arc<PreparedChatFrame>,
    pub(super) render_area: Rect,
    pub(super) text_render_area: Rect,
    pub(super) content_area: Rect,
    pub(super) top_band_lines: u16,
    pub(super) scroll: usize,
    pub(super) max_scroll: usize,
    pub(super) visible_end: usize,
    pub(super) show_native_scrollbar: bool,
    /// Prompts before the clear boundary, already cut from the slices below.
    pub(super) preview_start: usize,
    pub(super) wrapped_user_prompt_starts: &'a [usize],
    pub(super) wrapped_user_prompt_ends: &'a [usize],
    pub(super) user_prompt_texts: &'a [String],
}

/// Free-width profile of the visible rows, with images carved out.
pub(super) fn visible_margins(
    view: &VisibleTranscript<'_>,
    content_margins: &info_widget::Margins,
    viewport_height: usize,
) -> info_widget::Margins {
    let VisibleTranscript {
        app,
        prepared,
        content_area,
        top_band_lines,
        scroll,
        visible_end,
        ..
    } = *view;
    let mut margins = info_widget::Margins {
        right_widths: vec![0; top_band_lines as usize],
        left_widths: vec![0; top_band_lines as usize],
        centered: content_margins.centered,
        // Bind row `r` of the margin to transcript line `scroll_top + r` so info
        // widgets are residents of the transcript: they ride with the content they
        // were placed next to, whether the user is scrolling or new lines are
        // appending while pinned at the bottom. The top band (pinned todos +
        // prompt preview) is synthetic (not part of the scrolled transcript), so
        // offset by it to keep the content rows aligned.
        scroll_top: scroll.saturating_sub(top_band_lines as usize),
        content_start_row: top_band_lines as usize,
        content_churning: app.is_processing()
            || !app.streaming_text().is_empty()
            || app.has_pending_mouse_scroll_animation(),
        ..Default::default()
    };
    margins
        .right_widths
        .extend(content_margins.right_widths.clone());
    margins
        .left_widths
        .extend(content_margins.left_widths.clone());
    while margins.right_widths.len() < viewport_height {
        margins.right_widths.push(0);
    }
    while margins.left_widths.len() < viewport_height {
        margins.left_widths.push(0);
    }

    // Image placeholders are blank lines, so the margin scan above sees their
    // rows as fully free and would happily dock an info widget on top of the
    // picture. Carve every visible image region (and its label line) out of
    // the free-width profile. A region with unknown width (mermaid crop = 0)
    // occupies the full row.
    {
        let img_start = prepared
            .image_regions
            .partition_point(|region| region.end_line <= scroll);
        let img_end = prepared
            .image_regions
            .partition_point(|region| region.abs_line_idx < visible_end);
        for region in &prepared.image_regions[img_start..img_end] {
            let occupied = if region.width == 0 {
                content_area.width
            } else {
                region.width.min(content_area.width)
            };
            let leftover = content_area.width.saturating_sub(occupied);
            // Non-centered mode draws the image flush left, leaving all the
            // slack on the right; centered mode splits it across both sides.
            let free_right = if margins.centered {
                leftover / 2
            } else {
                leftover
            };
            // Include the label line directly above the region so a widget
            // can't sit flush against the image top either.
            let row_first = region.abs_line_idx.saturating_sub(1).max(scroll);
            let row_last = region.end_line.min(visible_end);
            for abs_line in row_first..row_last {
                let row = top_band_lines as usize + (abs_line - scroll);
                if let Some(width) = margins.right_widths.get_mut(row) {
                    *width = (*width).min(free_right);
                }
                if margins.centered
                    && let Some(width) = margins.left_widths.get_mut(row)
                {
                    // Centered images leave half the slack on each side.
                    *width = (*width).min(free_right);
                }
            }
        }
    }
    margins
}
