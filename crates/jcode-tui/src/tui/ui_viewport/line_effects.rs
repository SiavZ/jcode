// Purpose: Apply prompt animation, todo ages, completion flash and selection highlight to visible lines.
// Invariants: Effects change only the visible copy of the lines, never the prepared transcript.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/line_effects.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/ui/copy_queries.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/selection_highlight.rs
// ├── crates/jcode-tui/src/tui/ui/todo_completion_flash.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── external: chrono [runtime]
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
use super::*;

/// Pulse the colors of a prompt that just entered the viewport.
pub(super) fn apply_prompt_entry_animation(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
    anim: PromptViewportAnimation,
    now_ms: u64,
) {
    let VisibleTranscript {
        scroll,
        visible_end,
        wrapped_user_prompt_starts,
        wrapped_user_prompt_ends,
        ..
    } = *view;
    let t = (now_ms.saturating_sub(anim.start_ms) as f32 / PROMPT_ENTRY_ANIMATION_MS as f32)
        .clamp(0.0, 1.0);

    let prompt_idx = lower_bound(wrapped_user_prompt_starts, anim.line_idx);
    if prompt_idx < wrapped_user_prompt_starts.len()
        && wrapped_user_prompt_starts[prompt_idx] == anim.line_idx
    {
        let prompt_end = wrapped_user_prompt_ends
            .get(prompt_idx)
            .copied()
            .unwrap_or(anim.line_idx + 1);

        for abs_idx in anim.line_idx.max(scroll)..prompt_end.min(visible_end) {
            let rel_idx = abs_idx - scroll;
            if let Some(line) = visible_lines.get_mut(rel_idx) {
                let line_width = line.width().max(1) as f32;
                let mut consumed = 0usize;
                for span in &mut line.spans {
                    if !span.content.is_empty() {
                        let base_fg = match span.style.fg {
                            Some(c) => c,
                            None => user_text(),
                        };
                        let base_bg = span.style.bg.unwrap_or(user_bg());
                        let span_width = span.content.as_ref().width();
                        let span_center = if span_width == 0 {
                            consumed as f32 / line_width
                        } else {
                            (consumed as f32 + span_width as f32 * 0.5) / line_width
                        }
                        .clamp(0.0, 1.0);

                        let pulsed_fg = prompt_entry_color(base_fg, t);
                        let shimmer_fg = prompt_entry_shimmer_color(pulsed_fg, span_center, t);
                        let spotlight_bg = prompt_entry_bg_color(base_bg, t);

                        span.style = span.style.fg(shimmer_fg).bg(spotlight_bg);
                        consumed += span_width;
                    }
                }
            }
        }
    }
}

/// Refresh live relative ages (`finished Xs ago`) on visible todo completion
/// reports in place so cached transcript frames stay current without
/// invalidating the body cache.
pub(super) fn refresh_visible_todo_ages(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
    area: Rect,
    now_ms: u64,
) {
    let VisibleTranscript {
        app,
        prepared,
        scroll,
        visible_end,
        ..
    } = *view;
    let mut earliest_age_due_ms: Option<u64> = None;
    if let Some(body) = prepared
        .sections
        .iter()
        .find(|section| section.kind == PreparedSectionKind::Body)
    {
        let messages = app.display_messages();
        let now_utc = chrono::Utc::now();
        let content_width = area.width.saturating_sub(4).max(1) as usize;
        let mut prev_end = 0usize;
        for (msg_idx, boundary) in body.prepared.message_boundaries.iter().enumerate() {
            let start = body.line_start + prev_end;
            let end = body.line_start + boundary.wrapped_len;
            prev_end = boundary.wrapped_len;
            if end <= scroll || start >= visible_end {
                continue;
            }
            let Some(msg) = messages.get(msg_idx) else {
                continue;
            };
            if msg.role == "todos" {
                if let Some(lines) =
                    visible_lines.get_mut(start.max(scroll) - scroll..end.min(visible_end) - scroll)
                {
                    super::messages::animate_lane_spinners(lines);
                }
                continue;
            }
            let Some(completed_at) = crate::tui::ui::messages::todo_completion::completed_at(msg)
            else {
                continue;
            };
            for abs_idx in start.max(scroll)..end.min(visible_end) {
                if let Some(line) = visible_lines.get_mut(abs_idx - scroll) {
                    crate::tui::ui::messages::todo_completion::refresh_age_in_line(
                        line,
                        completed_at,
                        now_utc,
                        content_width,
                    );
                }
            }
            let delay = crate::tui::ui::messages::todo_completion::next_age_change_delay(
                completed_at,
                now_utc,
            );
            let due_ms = now_ms.saturating_add(delay.as_millis().min(u64::MAX as u128) as u64);
            earliest_age_due_ms = Some(earliest_age_due_ms.map_or(due_ms, |prev| prev.min(due_ms)));
        }
    }
    super::todo_completion_flash::record_visible_age_deadline(earliest_age_due_ms);
}

/// A todo completion report that just arrived pulses its text color briefly.
pub(super) fn pulse_new_todo_completion(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
    decorative_animations: bool,
    now_ms: u64,
) {
    let VisibleTranscript {
        app,
        prepared,
        scroll,
        visible_end,
        ..
    } = *view;
    if decorative_animations
        && let Some((msg_idx, t)) =
            super::todo_completion_flash::update(app.display_messages(), now_ms)
        && let Some(body) = prepared
            .sections
            .iter()
            .find(|section| section.kind == PreparedSectionKind::Body)
        && let Some(end) = body.prepared.message_boundaries.get(msg_idx)
    {
        let start = msg_idx
            .checked_sub(1)
            .and_then(|i| body.prepared.message_boundaries.get(i))
            .map_or(0, |b| b.wrapped_len);
        let (start, end) = (body.line_start + start, body.line_start + end.wrapped_len);
        for abs_idx in start.max(scroll)..end.min(visible_end) {
            if let Some(line) = visible_lines.get_mut(abs_idx - scroll) {
                super::todo_completion_flash::apply(line, t);
            }
        }
    }
}

/// Highlight the chat rows covered by the copy selection.
pub(super) fn highlight_chat_selection(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
) {
    let VisibleTranscript {
        app,
        prepared,
        scroll,
        visible_end,
        ..
    } = *view;
    if let Some(range) = app.copy_selection_range().filter(|range| {
        range.start.pane == crate::tui::CopySelectionPane::Chat
            && range.end.pane == crate::tui::CopySelectionPane::Chat
    }) {
        let (start, end) = if (range.start.abs_line, range.start.column)
            <= (range.end.abs_line, range.end.column)
        {
            (range.start, range.end)
        } else {
            (range.end, range.start)
        };

        for abs_idx in start.abs_line.max(scroll)..=end.abs_line.min(visible_end.saturating_sub(1))
        {
            let rel_idx = abs_idx.saturating_sub(scroll);
            if let Some(line) = visible_lines.get_mut(rel_idx) {
                let copy_start = prepared.wrapped_copy_offset(abs_idx).unwrap_or(0);
                let start_col = if abs_idx == start.abs_line {
                    start.column.max(copy_start)
                } else {
                    copy_start
                };
                let end_col = if abs_idx == end.abs_line {
                    end.column.max(copy_start)
                } else {
                    copy_viewport_line_text(abs_idx)
                        .map(|text| UnicodeWidthStr::width(text.as_str()))
                        .unwrap_or_else(|| line.width())
                };
                *line = highlight_line_selection(line, start_col, end_col);
            }
        }
    }
}

/// Clear image-placeholder marker rows.
pub(super) fn blank_image_markers(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
) {
    let VisibleTranscript {
        prepared,
        scroll,
        visible_end,
        ..
    } = *view;
    // Never draw image-placeholder marker text to the terminal. The marker
    // row only exists to carry `(hash, rows, cols)` into the prepare step,
    // which has already turned it into `prepared.image_regions`. Historically
    // it was drawn styled black-on-black and relied on staying invisible, but
    // terminal features can defeat that (kitty's translucent background /
    // contrast compositing, selection highlighting), leaking raw
    // "IIMG:<hash>:..." junk into the transcript whenever the image itself
    // is not painted over it (cold cache after a reload, prewarm in flight,
    // pinned mode). Video export is the one consumer that intentionally
    // scans printable markers out of the buffer, so it keeps them.
    if !crate::tui::mermaid::is_video_export_mode() {
        let marker_start = prepared
            .image_regions
            .partition_point(|region| region.abs_line_idx < scroll);
        for region in &prepared.image_regions[marker_start..] {
            if region.abs_line_idx >= visible_end {
                break;
            }
            let rel_idx = region.abs_line_idx - scroll;
            if let Some(line) = visible_lines.get_mut(rel_idx) {
                *line = Line::default();
            }
        }
    }
}
