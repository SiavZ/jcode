// Purpose: Record the copyable text of the panes a frame drew.
// Invariants: Recorded lines and margins match the drawn rows. A secondary render records nothing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/wrapped_line_map.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/display_width.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "Viewport snapshot helpers carry explicit render state to avoid hidden globals in call sites"
)]
fn record_copy_pane_snapshot(
    pane: crate::tui::CopySelectionPane,
    wrapped_plain_lines: Arc<Vec<String>>,
    wrapped_copy_offsets: Arc<Vec<usize>>,
    raw_plain_lines: Arc<Vec<String>>,
    wrapped_line_map: Arc<Vec<WrappedLineMap>>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    if secondary_render_active() {
        return;
    }
    #[cfg(test)]
    {
        TEST_COPY_VIEWPORT.with(|state| {
            *copy_snapshot_slot_mut(&mut state.borrow_mut(), pane) = Some(CopyViewportSnapshot {
                pane,
                data: CopyViewportData::Dense {
                    link_lines: None,
                    wrapped_plain_lines,
                    wrapped_copy_offsets,
                    raw_plain_lines,
                    wrapped_line_map,
                },
                scroll,
                visible_end,
                content_area,
                left_margins: left_margins.to_vec(),
            });
        });
        return;
    }
    #[cfg(not(test))]
    if let Ok(mut state) = copy_viewport_state().lock() {
        *copy_snapshot_slot_mut(&mut state, pane) = Some(CopyViewportSnapshot {
            pane,
            data: CopyViewportData::Dense {
                link_lines: None,
                wrapped_plain_lines,
                wrapped_copy_offsets,
                raw_plain_lines,
                wrapped_line_map,
            },
            scroll,
            visible_end,
            content_area,
            left_margins: left_margins.to_vec(),
        });
    }
}

pub(super) fn record_copy_viewport_frame_snapshot(
    prepared: Arc<PreparedChatFrame>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    if secondary_render_active() {
        return;
    }
    #[cfg(test)]
    {
        TEST_COPY_VIEWPORT.with(|state| {
            *copy_snapshot_slot_mut(&mut state.borrow_mut(), crate::tui::CopySelectionPane::Chat) =
                Some(CopyViewportSnapshot {
                    pane: crate::tui::CopySelectionPane::Chat,
                    data: CopyViewportData::ChatFrame { prepared },
                    scroll,
                    visible_end,
                    content_area,
                    left_margins: left_margins.to_vec(),
                });
        });
        return;
    }
    #[cfg(not(test))]
    if let Ok(mut state) = copy_viewport_state().lock() {
        *copy_snapshot_slot_mut(&mut state, crate::tui::CopySelectionPane::Chat) =
            Some(CopyViewportSnapshot {
                pane: crate::tui::CopySelectionPane::Chat,
                data: CopyViewportData::ChatFrame { prepared },
                scroll,
                visible_end,
                content_area,
                left_margins: left_margins.to_vec(),
            });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Viewport snapshot helpers carry explicit render state to avoid hidden globals in call sites"
)]
pub(crate) fn record_side_pane_snapshot_precomputed(
    lines: &[Line<'static>],
    wrapped_plain_lines: Arc<Vec<String>>,
    wrapped_copy_offsets: Arc<Vec<usize>>,
    raw_plain_lines: Arc<Vec<String>>,
    wrapped_line_map: Arc<Vec<WrappedLineMap>>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    record_copy_pane_snapshot(
        crate::tui::CopySelectionPane::SidePane,
        wrapped_plain_lines,
        wrapped_copy_offsets,
        raw_plain_lines,
        wrapped_line_map,
        scroll,
        visible_end,
        content_area,
        left_margins,
    );
    record_link_lines(crate::tui::CopySelectionPane::SidePane, lines);
}

fn record_link_lines(pane: crate::tui::CopySelectionPane, lines: &[Line<'static>]) {
    if secondary_render_active() {
        return;
    }
    // Only retain styled lines when they contain links. The common plain-text
    // pane path should not duplicate an entire rendered document every frame.
    let lines = lines
        .iter()
        .any(|line| {
            line.spans
                .iter()
                .any(|span| span.style.add_modifier.contains(Modifier::UNDERLINED))
        })
        .then(|| Arc::new(lines.to_vec()));
    let update = |state: &mut CopyViewportSnapshots| {
        if let Some(snapshot) = copy_snapshot_slot_mut(state, pane).as_mut()
            && let CopyViewportData::Dense { link_lines, .. } = &mut snapshot.data
        {
            *link_lines = lines;
        }
    };
    #[cfg(test)]
    TEST_COPY_VIEWPORT.with(|state| update(&mut state.borrow_mut()));
    #[cfg(not(test))]
    if let Ok(mut state) = copy_viewport_state().lock() {
        update(&mut state);
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Viewport snapshot helpers carry explicit render state to avoid hidden globals in call sites"
)]
#[cfg(test)]
pub(crate) fn record_copy_viewport_snapshot(
    wrapped_plain_lines: Arc<Vec<String>>,
    wrapped_copy_offsets: Arc<Vec<usize>>,
    raw_plain_lines: Arc<Vec<String>>,
    wrapped_line_map: Arc<Vec<WrappedLineMap>>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    record_copy_pane_snapshot(
        crate::tui::CopySelectionPane::Chat,
        wrapped_plain_lines,
        wrapped_copy_offsets,
        raw_plain_lines,
        wrapped_line_map,
        scroll,
        visible_end,
        content_area,
        left_margins,
    );
}

/// Record a real `ChatFrame` viewport snapshot for tests. Unlike
/// `record_copy_viewport_snapshot` (which records a `Dense` snapshot that cannot
/// resolve inline-image label lines), this preserves the `PreparedChatFrame` so
/// `inline_image_id_for_label_line` works end to end.
#[cfg(test)]
pub(crate) fn record_copy_viewport_frame_snapshot_for_test(
    prepared: Arc<PreparedChatFrame>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    record_copy_viewport_frame_snapshot(prepared, scroll, visible_end, content_area, left_margins);
}

pub(crate) fn line_left_margins_for_area(lines: &[Line<'static>], area_width: u16) -> Vec<u16> {
    lines
        .iter()
        .map(|line| {
            let alignment = line.alignment.unwrap_or(Alignment::Left);
            if alignment == Alignment::Left {
                // Left-aligned lines never have a margin, so skip measuring them.
                return 0;
            }
            let used = line.width().min(area_width as usize) as u16;
            let total_margin = area_width.saturating_sub(used);
            match alignment {
                Alignment::Left => 0,
                Alignment::Center => total_margin / 2,
                Alignment::Right => total_margin,
            }
        })
        .collect()
}

pub(crate) fn record_side_pane_snapshot(
    wrapped_lines: &[Line<'static>],
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
) {
    record_pane_snapshot_from_lines(
        crate::tui::CopySelectionPane::SidePane,
        wrapped_lines,
        scroll,
        visible_end,
        content_area,
    );
}

/// Record a copy-selection snapshot for the chat pane from already-wrapped
/// display lines. Used by full-screen overlays (e.g. `/changelog`) that replace
/// the chat viewport but still want drag-to-select-and-copy support. Each
/// display line is treated as a single raw line, so the copied text matches the
/// rendered text verbatim.
pub(crate) fn record_chat_overlay_copy_snapshot(
    wrapped_lines: &[Line<'static>],
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
) {
    record_pane_snapshot_from_lines(
        crate::tui::CopySelectionPane::Chat,
        wrapped_lines,
        scroll,
        visible_end,
        content_area,
    );
}

/// Record a copy-selection snapshot for the prompt composer (input box).
/// Called from `draw_input` each frame with the composer's wrapped rows so a
/// mouse drag over the text being typed selects and copies it, exactly like
/// the chat transcript (issue #430). Raw lines are the logical `\n`-separated
/// input lines, so selections spanning soft wraps copy the original text.
pub(crate) fn record_input_copy_snapshot(
    wrapped_plain_lines: Vec<String>,
    raw_plain_lines: Vec<String>,
    wrapped_line_map: Vec<WrappedLineMap>,
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
    left_margins: &[u16],
) {
    let wrapped_copy_offsets = vec![0usize; wrapped_plain_lines.len()];
    record_copy_pane_snapshot(
        crate::tui::CopySelectionPane::Input,
        Arc::new(wrapped_plain_lines),
        Arc::new(wrapped_copy_offsets),
        Arc::new(raw_plain_lines),
        Arc::new(wrapped_line_map),
        scroll,
        visible_end,
        content_area,
        left_margins,
    );
}

fn record_pane_snapshot_from_lines(
    pane: crate::tui::CopySelectionPane,
    wrapped_lines: &[Line<'static>],
    scroll: usize,
    visible_end: usize,
    content_area: Rect,
) {
    let left_margins = line_left_margins_for_area(wrapped_lines, content_area.width);
    let raw_plain_lines: Vec<String> = wrapped_lines.iter().map(line_plain_text).collect();
    let wrapped_line_map: Vec<WrappedLineMap> = raw_plain_lines
        .iter()
        .enumerate()
        .map(|(raw_line, text)| WrappedLineMap {
            raw_line,
            start_col: 0,
            end_col: line_display_width(text),
        })
        .collect();
    let visible_left_margins = left_margins
        .get(scroll..visible_end.min(left_margins.len()))
        .unwrap_or(&[]);
    record_copy_pane_snapshot(
        pane,
        Arc::new(raw_plain_lines.clone()),
        Arc::new(vec![0; wrapped_lines.len()]),
        Arc::new(raw_plain_lines),
        Arc::new(wrapped_line_map),
        scroll,
        visible_end,
        content_area,
        visible_left_margins,
    );
    record_link_lines(pane, wrapped_lines);
}
