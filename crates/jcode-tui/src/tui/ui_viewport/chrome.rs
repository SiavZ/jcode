// Purpose: Draw prompt bars, the lines-above count, the sticky prompt and the jump-to-bottom button.
// Invariants: Indicators never change scroll state. The button area is published in the frame that draws it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/chrome.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/prompt_preview.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_text.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// Draw the right-edge bar beside each visible user prompt.
pub(super) fn draw_user_prompt_bars(
    frame: &mut Frame,
    view: &VisibleTranscript<'_>,
    visible_user_lines: &[usize],
) {
    let VisibleTranscript {
        render_area,
        content_area,
        scroll,
        ..
    } = *view;
    let visible_height = content_area.height as usize;
    let right_x = render_area.x + render_area.width.saturating_sub(1);
    for &line_idx in visible_user_lines {
        if line_idx >= scroll && line_idx < scroll + visible_height {
            let screen_y = content_area.y + (line_idx - scroll) as u16;
            let bar_area = Rect {
                x: right_x,
                y: screen_y,
                width: 1,
                height: 1,
            };
            let bar = Paragraph::new(Span::styled("│", Style::default().fg(user_color())));
            frame.render_widget(bar, bar_area);
        }
    }
}

/// Show how many lines are above the viewport when there is no scrollbar.
pub(super) fn draw_lines_above_indicator(frame: &mut Frame, view: &VisibleTranscript<'_>) {
    let VisibleTranscript {
        render_area,
        scroll,
        show_native_scrollbar,
        ..
    } = *view;
    if !show_native_scrollbar && scroll > 0 {
        let indicator = format!("↑{}", scroll);
        let indicator_width = UnicodeWidthStr::width(indicator.as_str()) as u16;
        let indicator_area = Rect {
            x: render_area.x + render_area.width.saturating_sub(indicator_width + 2),
            y: render_area.y,
            width: indicator_width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                indicator,
                Style::default().fg(dim_color()),
            )])),
            indicator_area,
        );
    }
}

/// Draw the previous-prompt preview, or the expanded prompt history.
pub(super) fn draw_prompt_preview(frame: &mut Frame, view: &VisibleTranscript<'_>) {
    let VisibleTranscript {
        app,
        render_area,
        text_render_area,
        content_area,
        scroll,
        preview_start,
        wrapped_user_prompt_starts,
        user_prompt_texts,
        ..
    } = *view;
    if crate::config::config().display.prompt_preview && scroll > 0 && prompt_history_expanded() {
        let items = expanded_prompt_preview_items(
            wrapped_user_prompt_starts,
            user_prompt_texts,
            scroll,
            preview_start + app.compacted_hidden_user_prompts(),
        );
        if !items.is_empty() {
            let dim_style = Style::default().dim();
            let width = content_area.width.saturating_sub(1) as usize;
            let lines: Vec<Line<'static>> = items
                .into_iter()
                .map(|(num, text)| {
                    let mut line = Line::from(vec![
                        Span::styled(num, dim_style.fg(dim_color()).bg(user_bg())),
                        Span::styled("› ", dim_style.fg(user_color()).bg(user_bg())),
                        Span::styled(text, dim_style.fg(user_text()).bg(user_bg())),
                    ]);
                    if line.width() > width {
                        truncate_line_in_place_to_width(&mut line, width.saturating_sub(1));
                        line.spans
                            .push(Span::styled("…", dim_style.fg(dim_color()).bg(user_bg())));
                    }
                    line
                })
                .collect();
            let preview_area = Rect {
                x: content_area.x,
                y: render_area.y,
                width: content_area.width.saturating_sub(1),
                height: lines.len() as u16,
            };
            clear_area(frame, preview_area);
            frame.render_widget(Paragraph::new(lines), preview_area);
        }
    } else if crate::config::config().display.prompt_preview && scroll > 0 {
        let last_offscreen_prompt_idx =
            lower_bound(wrapped_user_prompt_starts, scroll).checked_sub(1);

        if let Some(prompt_order) = last_offscreen_prompt_idx
            && let Some(prompt_text) = user_prompt_texts.get(prompt_order)
        {
            let prompt_text = prompt_text.trim();
            if !prompt_text.is_empty() {
                let prompt_num =
                    preview_start + prompt_order + 1 + app.compacted_hidden_user_prompts();
                let align = if app.centered_mode() {
                    ratatui::layout::Alignment::Center
                } else {
                    ratatui::layout::Alignment::Left
                };
                let preview_lines =
                    prompt_preview_lines(prompt_num, prompt_text, text_render_area.width, align);

                let line_count = preview_lines.len() as u16;
                let preview_area = Rect {
                    x: content_area.x,
                    y: render_area.y,
                    width: content_area.width.saturating_sub(1),
                    height: line_count,
                };
                clear_area(frame, preview_area);
                frame.render_widget(Paragraph::new(preview_lines), preview_area);
            }
        }
    }
}

/// Draw the jump-to-bottom pill, or the plain lines-below indicator.
pub(super) fn draw_jump_to_bottom(
    frame: &mut Frame,
    view: &VisibleTranscript<'_>,
    margins: &mut info_widget::Margins,
) {
    let VisibleTranscript {
        app,
        render_area,
        text_render_area,
        top_band_lines,
        scroll,
        max_scroll,
        show_native_scrollbar,
        ..
    } = *view;
    let lines_below = max_scroll.saturating_sub(scroll);
    let jump_pill = if app.auto_scroll_paused() && lines_below > 0 {
        jump_to_bottom_pill_rect(
            text_render_area,
            top_band_lines,
            app.jump_to_bottom_key_label().as_deref(),
            lines_below,
        )
    } else {
        None
    };
    set_jump_to_bottom_area(jump_pill.as_ref().map(|(rect, _)| *rect));

    if let Some((pill_rect, pill_line)) = jump_pill {
        clear_area(frame, pill_rect);
        let block = ratatui::widgets::Block::default()
            .borders(ratatui::widgets::Borders::ALL)
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(Style::default().fg(accent_color()));
        frame.render_widget(
            Paragraph::new(pill_line)
                .alignment(Alignment::Center)
                .block(block),
            pill_rect,
        );
        // Keep info widgets from docking on top of the pill.
        let first = pill_rect.y.saturating_sub(render_area.y) as usize;
        for row in first..first.saturating_add(pill_rect.height as usize) {
            if let Some(width) = margins.right_widths.get_mut(row) {
                *width = 0;
            }
            if let Some(width) = margins.left_widths.get_mut(row) {
                *width = 0;
            }
        }
    } else if !show_native_scrollbar && app.auto_scroll_paused() && scroll < max_scroll {
        let indicator = format!("↓{}", max_scroll - scroll);
        let indicator_width = UnicodeWidthStr::width(indicator.as_str()) as u16;
        let indicator_area = Rect {
            x: render_area.x + render_area.width.saturating_sub(indicator_width + 2),
            y: render_area.y + render_area.height.saturating_sub(1),
            width: indicator_width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                indicator,
                Style::default().fg(queued_color()),
            )])),
            indicator_area,
        );
    }
}

/// Smallest chat viewport (rows) that still shows the "Jump to bottom" pill.
/// Below this the 3-row box would hide too much of the transcript, and the
/// `↓N` indicator is drawn instead.
const JUMP_TO_BOTTOM_MIN_VIEWPORT_ROWS: u16 = 10;

/// Screen rect and content line of the "Jump to bottom" pill, or `None` when
/// it doesn't fit. The pill is a 3-row rounded box on the last rows of the
/// chat viewport (directly above the input), centered in the chat column.
/// Optional parts (line count, then key hint) are dropped when narrow.
fn jump_to_bottom_pill_rect(
    area: Rect,
    top_band_lines: u16,
    key_label: Option<&str>,
    lines_below: usize,
) -> Option<(Rect, Line<'static>)> {
    const PILL_HEIGHT: u16 = 3;
    if area.height < JUMP_TO_BOTTOM_MIN_VIEWPORT_ROWS
        || area.height.saturating_sub(top_band_lines) < PILL_HEIGHT * 2
    {
        return None;
    }
    let key_span = key_label.map(|label| format!(" ({label})"));
    let count = format!(
        " · {lines_below} {} below",
        if lines_below == 1 { "line" } else { "lines" }
    );
    let build = |with_key: bool, with_count: bool| -> Line<'static> {
        let mut spans = vec![Span::styled(
            "Jump to bottom",
            Style::default().fg(accent_color()).bold(),
        )];
        if with_key && let Some(key) = &key_span {
            spans.push(Span::styled(key.clone(), Style::default().fg(dim_color())));
        }
        spans.push(Span::styled(
            " ↓",
            Style::default().fg(accent_color()).bold(),
        ));
        if with_count {
            spans.push(Span::styled(
                count.clone(),
                Style::default().fg(dim_color()),
            ));
        }
        Line::from(spans)
    };
    // Border (2) + one space of padding on each side (2).
    let chrome = 4u16;
    let line = [(true, true), (true, false), (false, false)]
        .into_iter()
        .map(|(key, count)| build(key, count))
        .find(|line| (line.width() as u16).saturating_add(chrome) <= area.width)?;
    let width = (line.width() as u16).saturating_add(chrome);
    let rect = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + area.height - PILL_HEIGHT,
        width,
        height: PILL_HEIGHT,
    };
    Some((rect, line))
}

static JUMP_TO_BOTTOM_AREA: std::sync::Mutex<Option<Rect>> = std::sync::Mutex::new(None);

/// Publish the on-screen rect of the "Jump to bottom" pill for the mouse
/// handler. `None` whenever the pill isn't drawn this frame.
pub(crate) fn set_jump_to_bottom_area(area: Option<Rect>) {
    if super::secondary_render_active() {
        return;
    }
    if let Ok(mut current) = JUMP_TO_BOTTOM_AREA.lock() {
        *current = area;
    }
}

pub(crate) fn jump_to_bottom_area() -> Option<Rect> {
    JUMP_TO_BOTTOM_AREA.lock().ok().and_then(|area| *area)
}
