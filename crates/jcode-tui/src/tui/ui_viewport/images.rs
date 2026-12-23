// Purpose: Draw the image regions that cross the viewport and prepare the images close to it.
// Invariants: Work is limited to regions in or near the viewport, and images stay inside the content area.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/images.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-mermaid/src/inline_fit.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_widget.rs
// ├── crates/jcode-tui-mermaid/src/widget_fit.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/prewarm.rs
// └── external: ratatui [runtime]
use super::*;

/// Build one Ratatui cell symbol that starts at the bottom-right of a reserved
/// math region, moves to its top-left, invokes Handterm's native LaTeX APC, and
/// restores the cursor where Ratatui expects it after printing one cell.
pub(super) fn handterm_native_latex_cell_symbol(
    source: &str,
    rows: u16,
    cols: u16,
) -> Option<String> {
    let apc = crate::tui::markdown::encode_handterm_latex_apc(source)?;
    let mut symbol = String::with_capacity(apc.len() + 32);
    symbol.push_str("\x1b[s");
    if rows > 1 {
        write!(symbol, "\x1b[{}A", rows - 1).ok()?;
    }
    if cols > 1 {
        write!(symbol, "\x1b[{}D", cols - 1).ok()?;
    }
    symbol.push_str(&apc);
    // Crossterm's backend records this as one printed cell. Restore the actual
    // terminal cursor and advance once so its state matches that accounting.
    symbol.push_str("\x1b[u\x1b[1C");
    Some(symbol)
}

/// Draw the inline images and native math whose rows are on screen.
pub(super) fn draw_visible_images(frame: &mut Frame, view: &VisibleTranscript<'_>) {
    let VisibleTranscript {
        app,
        prepared,
        content_area,
        scroll,
        visible_end,
        ..
    } = *view;
    let centered = app.centered_mode();
    let diagram_mode = app.diagram_mode();
    let pinned_diagrams = diagram_mode == crate::config::DiagramDisplayMode::Pinned;
    let visible_image_start = prepared
        .image_regions
        .partition_point(|region| region.end_line <= scroll);
    let visible_image_end = prepared
        .image_regions
        .partition_point(|region| region.abs_line_idx < visible_end);

    for region in &prepared.image_regions[visible_image_start..visible_image_end] {
        if region.height == 0 {
            continue;
        }
        let abs_idx = region.abs_line_idx;
        let hash = region.hash;
        let total_height = region.height;
        let image_end = region.end_line;
        let is_fit = region.render == jcode_tui_messages::ImageRegionRender::Fit;
        // Scale fit images into the exact box layout reserved for them
        // (`region.width` cols x `region.height` rows). Fitting into the
        // full content width instead let the rounded-up row count upscale
        // the picture a few cells wider than the margin carve assumed, so
        // it drew over info widgets docked beside it.
        let fit_cols = if region.width == 0 {
            content_area.width
        } else {
            region.width.min(content_area.width)
        };

        if let Some(native_latex) = crate::tui::markdown::handterm_native_latex_for_hash(hash) {
            // Native math writes real terminal cells rather than an overlay,
            // so draw it only when the complete reserved region is visible.
            // The ordinary paragraph pass has already cleared every cell in
            // the region; placing the APC in the bottom-right cell guarantees
            // it executes after those clears in Ratatui's row-major diff.
            if abs_idx >= scroll
                && image_end <= visible_end
                && region.height == native_latex.rows
                && region.width == native_latex.cols
                && native_latex.cols <= content_area.width
            {
                let top = content_area.y + (abs_idx - scroll) as u16;
                let x = content_area.x + native_latex.cols.saturating_sub(1);
                let y = top + native_latex.rows.saturating_sub(1);
                if let Some(symbol) = handterm_native_latex_cell_symbol(
                    &native_latex.source,
                    native_latex.rows,
                    native_latex.cols,
                ) && let Some(cell) = frame.buffer_mut().cell_mut((x, y))
                {
                    cell.set_symbol(&symbol)
                        .set_fg(ratatui::style::Color::Rgb(100, 160, 255));
                }
            }
            continue;
        }
        // Pinned mode only redirects mermaid diagrams (Crop) to the side
        // pane; inline raster images (Fit) always render in the flow.
        if pinned_diagrams && !is_fit {
            continue;
        }

        // Inline raster images are prepared lazily and off-thread: only
        // the ones actually on screen get decoded/scaled, and a cold image
        // schedules background prep instead of stalling this frame.
        let fit_ready = if is_fit && image_end > scroll && abs_idx < visible_end {
            super::inline_image_ui::ensure_drawable(hash, fit_cols, total_height)
        } else {
            true
        };

        if image_end > scroll && abs_idx < visible_end {
            if is_fit && !fit_ready {
                // Background prep in flight; leave the blank placeholder
                // rows this frame. A repaint is nudged on completion.
                continue;
            }
            let marker_visible = abs_idx >= scroll && abs_idx < visible_end;

            if marker_visible {
                let screen_y = (abs_idx - scroll) as u16;
                let available_height = content_area.height.saturating_sub(screen_y);
                let render_height = total_height.min(available_height);

                if render_height > 0 {
                    let image_area = Rect {
                        x: content_area.x,
                        y: content_area.y + screen_y,
                        width: content_area.width,
                        height: render_height,
                    };
                    let rows = if is_fit {
                        // Stable fit: scale once to the placeholder box and
                        // reuse the transmitted pixels for every frame.
                        // Kitty re-addresses terminal-retained pixels;
                        // other protocols crop a pre-scaled source so the
                        // visible slice never changes the image's scale.
                        if crate::tui::mermaid::render_image_widget_fit_stable(
                            hash,
                            image_area,
                            frame.buffer_mut(),
                            fit_cols,
                            total_height,
                            0,
                            centered,
                            true,
                        ) {
                            image_area.height
                        } else {
                            crate::tui::mermaid::render_image_widget_fit(
                                hash,
                                image_area,
                                frame.buffer_mut(),
                                centered,
                                true,
                            )
                        }
                    } else {
                        crate::tui::mermaid::render_image_widget(
                            hash,
                            image_area,
                            frame.buffer_mut(),
                            centered,
                            false,
                        )
                    };
                    if rows == 0 && !is_fit {
                        frame.render_widget(
                            Paragraph::new(Line::from(Span::styled(
                                "↗ mermaid diagram unavailable",
                                Style::default().fg(dim_color()),
                            ))),
                            image_area,
                        );
                    }
                }
            } else {
                let visible_start = scroll.max(abs_idx);
                let visible_end_img = visible_end.min(image_end);
                let screen_y = (visible_start - scroll) as u16;
                let render_height = (visible_end_img - visible_start) as u16;

                if render_height > 0 {
                    let image_area = Rect {
                        x: content_area.x,
                        y: content_area.y + screen_y,
                        width: content_area.width,
                        height: render_height,
                    };
                    if is_fit {
                        // Top scrolled off: keep the same scaled pixels and
                        // skip the hidden rows instead of rescaling into the
                        // smaller visible portion on every protocol.
                        let skip_rows = (visible_start - abs_idx) as u16;
                        if !crate::tui::mermaid::render_image_widget_fit_stable(
                            hash,
                            image_area,
                            frame.buffer_mut(),
                            fit_cols,
                            total_height,
                            skip_rows,
                            centered,
                            true,
                        ) {
                            crate::tui::mermaid::render_image_widget_fit(
                                hash,
                                image_area,
                                frame.buffer_mut(),
                                centered,
                                true,
                            );
                        }
                    } else {
                        crate::tui::mermaid::render_image_widget(
                            hash,
                            image_area,
                            frame.buffer_mut(),
                            centered,
                            true,
                        );
                    }
                }
            }
        }
    }
}

/// Look-ahead prefetch: warm inline raster images within a margin band
/// above/below the viewport so they are already decoded+scaled by the
/// time they scroll into view, killing the first-scroll "blank then
/// pop" hitch. Cheap and non-blocking: prefetch dedups against in-flight
/// and already-warm state, and only the background worker does real
/// work. Margin scales with viewport height so faster scrolls (which
/// cover more rows per frame) get a deeper warm band.
pub(super) fn prefetch_nearby_images(view: &VisibleTranscript<'_>) {
    let VisibleTranscript {
        prepared,
        content_area,
        scroll,
        visible_end,
        ..
    } = *view;
    if content_area.height > 0 {
        const PREFETCH_VIEWPORTS: usize = 2;
        let margin_lines = (content_area.height as usize)
            .saturating_mul(PREFETCH_VIEWPORTS)
            .max(1);
        let prefetch_start = scroll.saturating_sub(margin_lines);
        let prefetch_end = visible_end.saturating_add(margin_lines);
        let band_start = prepared
            .image_regions
            .partition_point(|region| region.end_line <= prefetch_start);
        let band_end = prepared
            .image_regions
            .partition_point(|region| region.abs_line_idx < prefetch_end);
        for region in &prepared.image_regions[band_start..band_end] {
            if region.height == 0 {
                continue;
            }
            // Only inline raster images use the prewarm pipeline; mermaid
            // crops build their own state at draw time. In pinned mode the
            // raster images still render in the flow, so always prefetch.
            if region.render != jcode_tui_messages::ImageRegionRender::Fit {
                continue;
            }
            // Skip the ones already on screen; the draw pass above warmed
            // them via ensure_drawable.
            let on_screen = region.end_line > scroll && region.abs_line_idx < visible_end;
            if on_screen {
                continue;
            }
            let fit_cols = if region.width == 0 {
                content_area.width
            } else {
                region.width.min(content_area.width)
            };
            super::inline_image_ui::prefetch(region.hash, fit_cols, region.height);
        }
    }
}
