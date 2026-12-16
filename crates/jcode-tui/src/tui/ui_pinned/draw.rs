// Purpose: Paint pinned page chrome, the visible selection, inline images and the native scrollbar.
// Invariants: Scroll is clamped before snapshot capture. Image painting follows the same clipped viewport as the text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui_layout.rs
// ├── crates/jcode-tui/src/tui/ui_panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_mermaid_debug.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_selection.rs
// ├── crates/jcode-tui/src/tui/ui_theme.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/ui_pinned/draw.rs
// └── crates/jcode-tui/src/tui/ui_pinned.rs
use super::*;

pub(in super::super) fn draw_side_panel_markdown(
    frame: &mut Frame,
    area: Rect,
    app: &dyn TuiState,
    snapshot: &crate::side_panel::SidePanelSnapshot,
    scroll: usize,
    focused: bool,
    centered: bool,
) {
    if area.width < 10 || area.height < 3 {
        return;
    }

    let Some(page) = snapshot.focused_page() else {
        return;
    };

    let page_index = snapshot
        .pages
        .iter()
        .position(|candidate| candidate.id == page.id)
        .map(|idx| idx + 1)
        .unwrap_or(1);
    let page_count = snapshot.pages.len();

    let border_style = side_panel_border_style(focused);
    let Some(content_shell_area) = side_panel_content_area(area) else {
        return;
    };
    let has_protocol = mermaid::protocol_type().is_some();
    let image_zoom_percent = app.side_panel_image_zoom_percent();
    // The first render measures whether a native scrollbar is needed. When one
    // is enabled, use the eventual one-column-narrower content area for Mermaid's
    // aspect profile on that measurement pass too. Otherwise each diagram queues
    // one cold render at full width and another after the scrollbar is reserved.
    let reserve_native_scrollbar =
        app.side_panel_native_scrollbar() && content_shell_area.width > 1;
    let mermaid_profile_area =
        side_panel_mermaid_profile_area(content_shell_area, reserve_native_scrollbar);
    let rendered_full_width = render_side_panel_markdown_cached_with_zoom_and_profile_area(
        page,
        content_shell_area,
        mermaid_profile_area,
        has_protocol,
        centered,
        image_zoom_percent,
    );

    let mut title_parts = vec![Span::styled(" side ", Style::default().fg(tool_color()))];
    title_parts.push(Span::styled(
        page.title.clone(),
        Style::default()
            .fg(rgb(180, 200, 255))
            .add_modifier(ratatui::style::Modifier::BOLD),
    ));
    title_parts.push(Span::styled(
        format!(" {}/{} ", page_index, page_count),
        Style::default().fg(dim_color()),
    ));
    let toggle_hint = format!(
        " {} {} ",
        crate::tui::keybind::side_panel_toggle_key_label(),
        if app.side_panel_fullscreen() {
            "hide"
        } else {
            "fullscreen"
        }
    );
    if Line::from(title_parts.clone()).width() + Line::from(toggle_hint.as_str()).width()
        // Leave room for the ` [close]` dismiss label drawn over the header.
        <= side_panel_inner(area).width.saturating_sub(8) as usize
    {
        title_parts.push(Span::styled(toggle_hint, Style::default().fg(dim_color())));
    }
    if focused {
        title_parts.push(Span::styled(
            " j/k scroll ",
            Style::default().fg(dim_color()),
        ));
        if page_count > 1 {
            title_parts.push(Span::styled(
                " Tab/Shift-Tab pages ",
                Style::default().fg(dim_color()),
            ));
        }
        title_parts.push(Span::styled(
            " Esc focus chat ",
            Style::default().fg(dim_color()),
        ));
    }
    if rendered_full_width.has_scrollable_images {
        title_parts.push(Span::styled(
            " readable ",
            Style::default()
                .fg(accent_color())
                .add_modifier(ratatui::style::Modifier::BOLD),
        ));
        title_parts.push(Span::styled(" scroll ", Style::default().fg(dim_color())));
        if focused {
            title_parts.push(Span::styled(
                " h/l pan +/- zoom ",
                Style::default().fg(dim_color()),
            ));
        }
    }
    if image_zoom_percent != 100 {
        title_parts.push(Span::styled(
            format!(" zoom {}% ", image_zoom_percent),
            Style::default().fg(accent_color()),
        ));
    }

    let Some(content_shell_area) =
        super::super::draw_right_rail_chrome(frame, area, Line::from(title_parts), border_style)
    else {
        return;
    };
    let show_native_scrollbar = super::super::native_scrollbar_visible(
        app.side_panel_native_scrollbar() && content_shell_area.width > 1,
        rendered_full_width.lines.len(),
        content_shell_area.height as usize,
    );
    let (content_inner, scrollbar_area) =
        super::super::split_native_scrollbar_area(content_shell_area, show_native_scrollbar);
    if content_inner.width == 0 || content_inner.height == 0 {
        return;
    }
    let rendered = if show_native_scrollbar {
        render_side_panel_markdown_cached_with_zoom(
            page,
            content_inner,
            has_protocol,
            centered,
            image_zoom_percent,
        )
    } else {
        rendered_full_width
    };

    super::super::set_pinned_pane_total_lines(rendered.lines.len());
    let max_scroll = rendered
        .lines
        .len()
        .saturating_sub(content_inner.height as usize);
    super::super::set_last_diff_pane_max_scroll(max_scroll);
    let clamped_scroll = scroll.min(max_scroll);
    super::super::set_last_diff_pane_effective_scroll(clamped_scroll);

    let mut visible_lines: Vec<Line<'static>> = rendered
        .lines
        .iter()
        .skip(clamped_scroll)
        .take(content_inner.height as usize)
        .cloned()
        .collect();
    let visible_end = clamped_scroll + visible_lines.len();
    let visible_left_margins = rendered
        .left_margins
        .get(clamped_scroll..visible_end.min(rendered.left_margins.len()))
        .unwrap_or(&[]);
    record_side_pane_snapshot_precomputed(
        &rendered.lines,
        rendered.wrapped_plain_lines.clone(),
        rendered.wrapped_copy_offsets.clone(),
        rendered.raw_plain_lines.clone(),
        rendered.wrapped_line_map.clone(),
        clamped_scroll,
        visible_end,
        content_inner,
        visible_left_margins,
    );
    apply_side_selection_highlight(app, &mut visible_lines, clamped_scroll);
    super::super::clear_area(frame, content_inner);
    frame.render_widget(Paragraph::new(visible_lines), content_inner);

    if let Some(scrollbar_area) = scrollbar_area {
        super::super::clear_area(frame, scrollbar_area);
        super::super::render_native_scrollbar(
            frame,
            scrollbar_area,
            clamped_scroll,
            rendered.lines.len(),
            content_inner.height as usize,
            focused,
        );
    }

    let mut visible_mermaids: Vec<SidePanelVisibleMermaidDebug> = Vec::new();
    if has_protocol {
        let mermaid_aspect_ratio =
            side_panel_mermaid_preferred_aspect_ratio(page, content_inner, true);
        mermaid::with_preferred_aspect_ratio(mermaid_aspect_ratio, || {
            let font_size_px = mermaid::get_font_size().unwrap_or((8, 16));
            for (image_index, placement) in rendered.image_placements.iter().enumerate() {
                let image_start = placement.after_text_line;
                let image_end = image_start.saturating_add(placement.rows as usize);
                let viewport_start = clamped_scroll;
                let viewport_end = clamped_scroll.saturating_add(content_inner.height as usize);
                if image_end <= viewport_start || image_start >= viewport_end {
                    continue;
                }

                let visible_start = image_start.max(viewport_start);
                let visible_end = image_end.min(viewport_end);
                let y_in_inner = visible_start.saturating_sub(viewport_start) as u16;
                let avail_rows = visible_end.saturating_sub(visible_start) as u16;
                if avail_rows < 2 {
                    continue;
                }
                let img_area = Rect {
                    x: content_inner.x,
                    y: content_inner.y + y_in_inner,
                    width: content_inner.width,
                    height: avail_rows,
                };
                match placement.render_mode {
                    SidePanelImageRenderMode::Fit => {
                        if let Some((_, width, height)) = mermaid::get_cached_png(placement.hash) {
                            if let Some(plan) = plan_fit_image_render(
                                content_inner,
                                clamped_scroll,
                                image_start,
                                placement.rows,
                                width,
                                height,
                                centered,
                            ) {
                                let visible_widget_rect = match plan {
                                    FitImageRenderPlan::Full { area } => {
                                        super::super::panel_image_preview::record_image(
                                            area,
                                            placement.hash,
                                        );
                                        mermaid::render_image_widget_scale(
                                            placement.hash,
                                            area,
                                            frame.buffer_mut(),
                                            false,
                                        );
                                        area
                                    }
                                    FitImageRenderPlan::ClippedViewport {
                                        area,
                                        scroll_y,
                                        zoom_percent,
                                    } => {
                                        super::super::panel_image_preview::record_image(
                                            area,
                                            placement.hash,
                                        );
                                        mermaid::render_image_widget_viewport_precise(
                                            placement.hash,
                                            area,
                                            frame.buffer_mut(),
                                            0,
                                            scroll_y,
                                            zoom_percent as u16,
                                            false,
                                        );
                                        area
                                    }
                                };

                                let probe = build_side_panel_mermaid_probe_from_image(
                                    width,
                                    height,
                                    content_inner.width,
                                    content_inner.height,
                                    font_size_px,
                                    centered,
                                );
                                let visible_widget = probe_rect(
                                    Rect::new(
                                        0,
                                        0,
                                        visible_widget_rect.width,
                                        visible_widget_rect.height,
                                    ),
                                    content_inner.width,
                                    content_inner.height,
                                );
                                visible_mermaids.push(SidePanelVisibleMermaidDebug {
                                    image_index,
                                    hash: format!("{:016x}", placement.hash),
                                    reserved_rows: placement.rows,
                                    visible_rows: avail_rows,
                                    render_mode: probe.render_mode.clone(),
                                    rendered_png_width_px: width,
                                    rendered_png_height_px: height,
                                    layout_fit: probe.layout_fit,
                                    widget_fit: probe.widget_fit,
                                    visible_widget: visible_widget.clone(),
                                    log: format!(
                                        "image#{image_index} {} visible={}x{} cells ({:.1}% area)",
                                        probe.render_mode,
                                        visible_widget.width_cells,
                                        visible_widget.height_cells,
                                        visible_widget.area_utilization_percent,
                                    ),
                                });
                            }
                        } else {
                            super::super::panel_image_preview::record_image(
                                img_area,
                                placement.hash,
                            );
                            mermaid::render_image_widget_scale(
                                placement.hash,
                                img_area,
                                frame.buffer_mut(),
                                false,
                            );
                        }
                    }
                    SidePanelImageRenderMode::ScrollableViewport { zoom_percent } => {
                        let scroll_y = visible_start.saturating_sub(image_start) as i32;
                        let side_pane_scroll_x = app.diff_pane_scroll_x();
                        let scroll_x = mermaid::get_cached_png(placement.hash)
                            .map(|(_, width, _)| {
                                side_panel_viewport_scroll_x(
                                    width,
                                    img_area.width,
                                    zoom_percent,
                                    centered,
                                    mermaid::get_font_size(),
                                    side_pane_scroll_x,
                                )
                            })
                            .unwrap_or(0);
                        super::super::panel_image_preview::record_image(img_area, placement.hash);
                        mermaid::render_image_widget_viewport_precise(
                            placement.hash,
                            img_area,
                            frame.buffer_mut(),
                            scroll_x,
                            scroll_y,
                            zoom_percent,
                            false,
                        );
                        if let Some((_, width, height)) = mermaid::get_cached_png(placement.hash) {
                            let probe = build_side_panel_mermaid_probe_from_image(
                                width,
                                height,
                                content_inner.width,
                                content_inner.height,
                                font_size_px,
                                centered,
                            );
                            let visible_widget = probe_rect(
                                Rect::new(0, 0, img_area.width, img_area.height),
                                content_inner.width,
                                content_inner.height,
                            );
                            visible_mermaids.push(SidePanelVisibleMermaidDebug {
                                image_index,
                                hash: format!("{:016x}", placement.hash),
                                reserved_rows: placement.rows,
                                visible_rows: avail_rows,
                                render_mode: probe.render_mode.clone(),
                                rendered_png_width_px: width,
                                rendered_png_height_px: height,
                                layout_fit: probe.layout_fit,
                                widget_fit: probe.widget_fit,
                                visible_widget: visible_widget.clone(),
                                log: format!(
                                    "image#{image_index} {} visible={}x{} cells ({:.1}% area)",
                                    probe.render_mode,
                                    visible_widget.width_cells,
                                    visible_widget.height_cells,
                                    visible_widget.area_utilization_percent,
                                ),
                            });
                        }
                    }
                }
            }
        });
    }

    with_side_panel_debug_mut(|debug| {
        debug.live_snapshot = Some(SidePanelLiveDebugSnapshot {
            page_id: page.id.clone(),
            page_title: page.title.clone(),
            pane_width_cells: content_inner.width,
            pane_height_cells: content_inner.height,
            total_lines: rendered.lines.len(),
            scroll_offset: clamped_scroll,
            max_scroll,
            total_mermaids: rendered.image_placements.len(),
            visible_mermaids,
        });
    });
}
