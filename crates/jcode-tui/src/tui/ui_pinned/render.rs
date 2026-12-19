// Purpose: Prepare styled text, image placements and copy coordinates for a focused page.
// Invariants: Text wrapping is independent of viewport height. Final layout keys include height and zoom, and each cache retains at most twelve entries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_box.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/image_paths.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_layout.rs
// ├── crates/jcode-tui/src/tui/ui_pinned_utils.rs
// ├── crates/jcode-tui/src/tui/ui_theme.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/ui_pinned/render.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/cache_tests.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/render_tests.rs
// └── crates/jcode-tui/src/tui/ui_pinned_tests.rs
use super::*;

type SidePaneSnapshotCache = (
    std::sync::Arc<Vec<String>>,
    std::sync::Arc<Vec<usize>>,
    std::sync::Arc<Vec<String>>,
    std::sync::Arc<Vec<WrappedLineMap>>,
    Vec<u16>,
);

fn build_side_pane_snapshot_cache(
    lines: &[Line<'static>],
    inner_width: u16,
) -> SidePaneSnapshotCache {
    let plain_lines: Vec<String> = lines.iter().map(super::super::line_plain_text).collect();
    let wrapped_line_map: Vec<WrappedLineMap> = plain_lines
        .iter()
        .enumerate()
        .map(|(raw_line, text)| WrappedLineMap {
            raw_line,
            start_col: 0,
            end_col: unicode_width::UnicodeWidthStr::width(text.as_str()),
        })
        .collect();
    let copy_offsets = vec![0; plain_lines.len()];
    let left_margins = line_left_margins_for_area(lines, inner_width);
    let plain_lines = std::sync::Arc::new(plain_lines);
    (
        plain_lines.clone(),
        std::sync::Arc::new(copy_offsets),
        plain_lines,
        std::sync::Arc::new(wrapped_line_map),
        left_margins,
    )
}

pub(crate) fn prewarm_focused_side_panel(
    snapshot: &crate::side_panel::SidePanelSnapshot,
    terminal_width: u16,
    terminal_height: u16,
    ratio_percent: u8,
    has_protocol: bool,
    centered: bool,
) -> bool {
    let Some(page) = snapshot.focused_page() else {
        return false;
    };
    let Some(area) = estimate_side_panel_pane_area(terminal_width, terminal_height, ratio_percent)
    else {
        return false;
    };
    let Some(inner) = side_panel_content_area(area) else {
        return false;
    };
    if inner.width == 0 || inner.height == 0 {
        return false;
    }
    render_side_panel_markdown_cached(page, inner, has_protocol, centered);
    true
}

pub(super) fn render_side_panel_markdown_cached(
    page: &crate::side_panel::SidePanelPage,
    inner: Rect,
    has_protocol: bool,
    centered: bool,
) -> RenderedSidePanelCache {
    render_side_panel_markdown_cached_with_zoom(page, inner, has_protocol, centered, 100)
}

pub(super) fn render_side_panel_markdown_cached_with_zoom(
    page: &crate::side_panel::SidePanelPage,
    inner: Rect,
    has_protocol: bool,
    centered: bool,
    image_zoom_percent: u8,
) -> RenderedSidePanelCache {
    render_side_panel_markdown_cached_with_zoom_and_profile_area(
        page,
        inner,
        inner,
        has_protocol,
        centered,
        image_zoom_percent,
    )
}

pub(super) fn render_side_panel_markdown_cached_with_zoom_and_profile_area(
    page: &crate::side_panel::SidePanelPage,
    inner: Rect,
    mermaid_profile_area: Rect,
    has_protocol: bool,
    centered: bool,
    image_zoom_percent: u8,
) -> RenderedSidePanelCache {
    let content_signature = side_panel_content_signature(page);
    let mermaid_aspect_ratio =
        side_panel_mermaid_preferred_aspect_ratio(page, mermaid_profile_area, has_protocol);
    let mermaid_aspect_bucket = mermaid::preferred_aspect_ratio_bucket(mermaid_aspect_ratio);
    let key = SidePanelRenderKey {
        page_id: page.id.clone(),
        content_signature,
        inner_width: inner.width,
        inner_height: inner.height,
        has_protocol,
        centered,
        show_link_urls: crate::config::config().display.show_link_urls,
        image_zoom_percent,
        mermaid_epoch: crate::tui::mermaid::deferred_render_epoch(),
        mermaid_aspect_bucket,
    };

    if let Some(rendered) = with_side_panel_render_cache_mut(|cache| {
        let rendered = cache.entries.get(&key).cloned();
        if rendered.is_some() {
            lru_touch(&mut cache.order, &key);
            cache.order.push_back(key.clone());
        }
        rendered
    }) {
        with_side_panel_debug_mut(|debug| {
            debug.stats.render_cache_hits += 1;
        });
        return rendered;
    }
    with_side_panel_debug_mut(|debug| {
        debug.stats.render_cache_misses += 1;
    });

    let rendered_markdown = render_side_panel_markdown_lines_cached(
        page,
        content_signature,
        inner.width,
        has_protocol,
        centered,
        mermaid_aspect_ratio,
        mermaid_aspect_bucket,
    );

    let align = if centered {
        Alignment::Center
    } else {
        Alignment::Left
    };
    let mut text_lines: Vec<Line<'static>> = Vec::new();
    let mut image_placements: Vec<SidePanelImagePlacement> = Vec::new();

    for (idx, line) in rendered_markdown.rendered_markdown.iter().enumerate() {
        if let Some(hash) = rendered_markdown.placeholder_hashes[idx] {
            let mut image_layout = estimate_side_panel_image_layout(
                hash,
                inner,
                text_lines.len(),
                rendered_markdown.has_following_content_after[idx],
            );
            if image_zoom_percent != 100
                && let Some((_, _, height)) = mermaid::get_cached_png(hash)
            {
                let (_, cell_h) = mermaid::get_font_size().unwrap_or((8, 16));
                let image_h_cells =
                    super::super::diagram_pane::div_ceil_u32(height.max(1), cell_h.max(1) as u32)
                        .max(1);
                let rows = scaled_image_rows(image_h_cells, image_zoom_percent as u16)
                    .max(SIDE_PANEL_INLINE_IMAGE_MIN_ROWS);
                image_layout = SidePanelImageLayout {
                    rows,
                    render_mode: SidePanelImageRenderMode::ScrollableViewport {
                        zoom_percent: image_zoom_percent as u16,
                    },
                };
            }
            image_placements.push(SidePanelImagePlacement {
                after_text_line: text_lines.len(),
                hash,
                rows: image_layout.rows,
                render_mode: image_layout.render_mode,
            });
            for _ in 0..image_layout.rows {
                text_lines.push(Line::from(""));
            }
            continue;
        }
        text_lines.push(align_if_unset(line.clone(), align));
    }

    if centered {
        crate::tui::markdown::recenter_structured_blocks_for_display(
            &mut text_lines,
            inner.width as usize,
        );
    }

    if text_lines.is_empty() {
        text_lines.push(Line::from(Span::styled(
            "No side panel content yet",
            Style::default().fg(dim_color()),
        )));
    }

    let has_scrollable_images = image_placements
        .iter()
        .any(|placement| placement.render_mode.is_scrollable());

    let (
        wrapped_plain_lines,
        wrapped_copy_offsets,
        raw_plain_lines,
        wrapped_line_map,
        left_margins,
    ) = build_side_pane_snapshot_cache(&text_lines, inner.width);

    let rendered = RenderedSidePanelCache {
        lines: text_lines,
        wrapped_plain_lines,
        wrapped_copy_offsets,
        raw_plain_lines,
        wrapped_line_map,
        left_margins,
        image_placements,
        has_scrollable_images,
    };

    with_side_panel_render_cache_mut(|cache| {
        lru_touch(&mut cache.order, &key);
        cache.entries.insert(key.clone(), rendered.clone());
        cache.order.push_back(key);
        while cache.order.len() > SIDE_PANEL_RENDER_CACHE_LIMIT {
            if let Some(oldest) = cache.order.pop_front() {
                cache.entries.remove(&oldest);
            }
        }
    });

    rendered
}

fn render_side_panel_markdown_lines_cached(
    page: &crate::side_panel::SidePanelPage,
    content_signature: u64,
    inner_width: u16,
    has_protocol: bool,
    centered: bool,
    mermaid_aspect_ratio: Option<f32>,
    mermaid_aspect_bucket: Option<u16>,
) -> RenderedSidePanelMarkdown {
    let key = SidePanelMarkdownKey {
        page_id: page.id.clone(),
        content_signature,
        inner_width,
        has_protocol,
        centered,
        show_link_urls: crate::config::config().display.show_link_urls,
        mermaid_epoch: crate::tui::mermaid::deferred_render_epoch(),
        mermaid_aspect_bucket,
    };

    if let Some(rendered) = with_side_panel_markdown_cache_mut(|cache| {
        let rendered = cache.entries.get(&key).cloned();
        if rendered.is_some() {
            lru_touch(&mut cache.order, &key);
            cache.order.push_back(key.clone());
        }
        rendered
    }) {
        with_side_panel_debug_mut(|debug| {
            debug.stats.markdown_cache_hits += 1;
        });
        return rendered;
    }
    with_side_panel_debug_mut(|debug| {
        debug.stats.markdown_cache_misses += 1;
    });

    let saved_centered = markdown::center_code_blocks();
    markdown::set_center_code_blocks(centered);
    // Pin the diagram mode for this render only (thread-local scope): the
    // side panel always renders diagrams inline. Using the process-global
    // override here would race concurrent renders/tests that read or set it.
    let rendered_lines =
        markdown::with_diagram_mode_scope(crate::config::DiagramDisplayMode::None, || {
            mermaid::with_preferred_aspect_ratio(mermaid_aspect_ratio, || {
                markdown::render_markdown_with_width(&page.content, Some(inner_width as usize))
            })
        });
    let rendered_lines = if has_protocol {
        rendered_lines
            .into_iter()
            .map(|line| markdown_image_line_to_placeholder(page, line).unwrap_or_else(|line| line))
            .collect()
    } else {
        rendered_lines
    };
    let lines = wrap_side_panel_markdown_lines(rendered_lines, inner_width as usize);
    markdown::set_center_code_blocks(saved_centered);

    let placeholder_hashes: Vec<Option<u64>> = if has_protocol {
        lines
            .iter()
            .map(|line| {
                mermaid::parse_image_placeholder(line).or_else(|| {
                    // Mermaid diagrams now emit inline-fit markers (same as
                    // raster images); the side panel draws them through its
                    // own placement machinery, keyed by hash.
                    mermaid::parse_inline_image_placeholder(line).map(|(hash, _, _)| hash)
                })
            })
            .collect()
    } else {
        vec![None; lines.len()]
    };
    let mut has_following_content_after = vec![false; lines.len()];
    let mut seen_non_image_content = false;
    for idx in (0..lines.len()).rev() {
        has_following_content_after[idx] = seen_non_image_content;
        if placeholder_hashes[idx].is_none() && lines[idx].width() > 0 {
            seen_non_image_content = true;
        }
    }

    let rendered = RenderedSidePanelMarkdown {
        rendered_markdown: lines,
        placeholder_hashes,
        has_following_content_after,
    };

    with_side_panel_markdown_cache_mut(|cache| {
        lru_touch(&mut cache.order, &key);
        cache.entries.insert(key.clone(), rendered.clone());
        cache.order.push_back(key);
        while cache.order.len() > SIDE_PANEL_MARKDOWN_CACHE_LIMIT {
            if let Some(oldest) = cache.order.pop_front() {
                cache.entries.remove(&oldest);
            }
        }
    });

    rendered
}
