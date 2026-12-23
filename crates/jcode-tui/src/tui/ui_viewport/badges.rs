// Purpose: Place and draw the copy and expand badges on visible rows.
// Invariants: A badge is drawn only where its row leaves room, and each key is used once per frame.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/badges.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/visible_copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_text.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;
use crate::tui::app::CopyBadgeUiState;

pub(super) fn expand_badge_spans(
    alt_label: &str,
    alt_active: bool,
    shift_active: bool,
    key_active: bool,
    expanded: bool,
) -> [Span<'static>; 7] {
    let dim = Style::default().fg(dim_color());
    let modifier = |active| {
        if active {
            Style::default().fg(queued_color()).bold()
        } else {
            dim
        }
    };
    let key_style = if key_active {
        Style::default().fg(accent_color()).bold()
    } else {
        dim
    };
    let (label, label_style) = if expanded {
        (" ✓ Expanded", Style::default().fg(ai_color()).bold())
    } else {
        (" expand", dim)
    };
    [
        Span::styled(" ", dim),
        Span::styled("[", dim),
        Span::styled(alt_label.to_owned(), modifier(alt_active)),
        Span::styled("⇧", modifier(shift_active)),
        Span::styled("E", key_style),
        Span::styled("]", dim),
        Span::styled(label, label_style),
    ]
}

pub(super) fn expand_badge_target_line(active: &ActiveFileDiffContext, inline: bool) -> usize {
    if inline {
        active.end_line.saturating_sub(1).max(active.start_line)
    } else {
        active.start_line
    }
}

/// Give each visible copy target a badge key and line, and reserve its margin.
pub(super) fn assign_copy_badges(
    view: &VisibleTranscript<'_>,
    visible_lines: &[Line<'static>],
    margins: &mut info_widget::Margins,
    copy_badge_ui: &CopyBadgeUiState,
    copy_badge_now: std::time::Instant,
) -> (Vec<VisibleCopyTarget>, Vec<(usize, char)>) {
    let VisibleTranscript {
        prepared,
        content_area,
        scroll,
        visible_end,
        ..
    } = *view;
    let mut visible_copy_targets: Vec<VisibleCopyTarget> = Vec::new();
    let mut badge_assignments: Vec<(usize, char)> = Vec::new();
    let first_visible_copy_target = prepared
        .copy_targets
        .partition_point(|target| target.end_line <= scroll);
    for (slot, target) in prepared.copy_targets[first_visible_copy_target..]
        .iter()
        .take_while(|target| target.start_line < visible_end)
        .take(COPY_BADGE_KEYS.len())
        .enumerate()
    {
        let key = COPY_BADGE_KEYS[slot];
        visible_copy_targets.push(VisibleCopyTarget {
            key,
            kind_label: target.kind.label(),
            copied_notice: target.kind.copied_notice(),
            content: target.content.clone(),
            badge_rect: None,
        });
        // Prefer a line in the block with enough free width so the badge
        // doesn't cut off content (full-width blockquote lines especially).
        let badge_line = pick_copy_badge_line(
            target.badge_line,
            target.start_line,
            target.end_line,
            scroll,
            visible_end,
            visible_lines,
            content_area.width as usize,
            copy_badge_reserved_width(key, copy_badge_ui, copy_badge_now),
        );
        badge_assignments.push((badge_line, key));
    }
    reserve_copy_badge_margins(
        margins,
        scroll,
        visible_end,
        &badge_assignments,
        copy_badge_ui,
        copy_badge_now,
    );
    (visible_copy_targets, badge_assignments)
}

/// Mark the rows of the edit shown in the file diff pane.
pub(super) fn mark_active_file_edit(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
    active: &ActiveFileDiffContext,
) {
    let VisibleTranscript {
        scroll,
        visible_end,
        ..
    } = *view;
    let highlight_style = Style::default().fg(file_link_color()).bold();
    let accent_style = Style::default().fg(file_link_color());

    for abs_idx in active.start_line.max(scroll)..active.end_line.min(visible_end) {
        let rel_idx = abs_idx.saturating_sub(scroll);
        if let Some(line) = visible_lines.get_mut(rel_idx) {
            if abs_idx == active.start_line {
                line.spans.insert(
                    0,
                    Span::styled(format!("→ edit#{} ", active.edit_index), highlight_style),
                );
            } else {
                line.spans.insert(0, Span::styled("  │ ", accent_style));
            }
        }
    }
}

/// Draw the expand badge on the active edit and publish its click area.
pub(super) fn draw_expand_badge(
    visible_lines: &mut [Line<'static>],
    margins: &mut info_widget::Margins,
    view: &VisibleTranscript<'_>,
    active_inline_edit_context: &Option<ActiveFileDiffContext>,
    copy_badge_ui: &CopyBadgeUiState,
    copy_badge_now: std::time::Instant,
    expand_feedback_active: bool,
) {
    let VisibleTranscript {
        app,
        content_area,
        top_band_lines,
        scroll,
        visible_end,
        ..
    } = *view;
    super::set_visible_expand_edit_badge(false, None);
    super::set_visible_expand_edit_badge_rect(None);

    let expand_badge_line = if expand_feedback_active {
        active_inline_edit_context
            .as_ref()
            .map(|active| expand_badge_target_line(active, app.diff_mode().is_inline()))
            .or(copy_badge_ui.expand_feedback_line)
    } else {
        active_inline_edit_context
            .as_ref()
            .filter(|active| active.expandable && !app.diff_mode().is_full_inline())
            .map(|active| expand_badge_target_line(active, app.diff_mode().is_inline()))
    };

    let badge_text = if expand_feedback_active {
        " ✓ Expanded"
    } else {
        " expand"
    };
    let reserved = expand_badge_reserved_width(badge_text);
    // Never wrap shortcut chrome or expose an invisible click target.
    if let Some(mut badge_line) =
        expand_badge_line.filter(|_| reserved <= content_area.width as usize)
    {
        if expand_feedback_active && visible_end > scroll {
            badge_line = badge_line.clamp(scroll, visible_end.saturating_sub(1));
        }
        if badge_line >= scroll && badge_line < visible_end {
            let rel_idx = badge_line - scroll;
            if let Some(line) = visible_lines.get_mut(rel_idx) {
                let max_content_width = (content_area.width as usize).saturating_sub(reserved);
                truncate_line_for_copy_badge(line, max_content_width);

                // Reserve the badge's width in the info-widget margin profile so a
                // floating widget (e.g. the KV cache panel) docks far enough left to
                // clear the appended `[Alt⇧E] expand` block instead of being
                // squeezed into a too-narrow slot that wraps/collides with it. The
                // margin row for `visible_lines[rel_idx]` is offset by the synthetic
                // top band (pinned todos + prompt preview), matching the
                // image-region carve above.
                let margin_row = top_band_lines as usize + rel_idx;
                if let Some(width) = margins.right_widths.get_mut(margin_row) {
                    *width = (*width).saturating_sub(reserved as u16);
                }

                let badge_start = line.width().saturating_add(1);
                line.spans.extend(expand_badge_spans(
                    &copy_badge_alt_label(),
                    copy_badge_ui.alt_is_active(copy_badge_now),
                    copy_badge_ui.shift_is_active(copy_badge_now),
                    copy_badge_ui.key_is_active('e', copy_badge_now),
                    expand_feedback_active,
                ));

                let final_width = line.width();
                let aligned_x = match line.alignment.unwrap_or(Alignment::Left) {
                    Alignment::Center => content_area
                        .x
                        .saturating_add(content_area.width.saturating_sub(final_width as u16) / 2),
                    Alignment::Right => content_area
                        .x
                        .saturating_add(content_area.width.saturating_sub(final_width as u16)),
                    Alignment::Left => content_area.x,
                };
                super::set_visible_expand_edit_badge_rect(Some(Rect {
                    x: aligned_x.saturating_add(badge_start as u16),
                    y: content_area.y.saturating_add(rel_idx as u16),
                    width: final_width.saturating_sub(badge_start) as u16,
                    height: 1,
                }));
                super::set_visible_expand_edit_badge(true, Some(badge_line));
            }
        }
    }
}

/// Draw the copy badges and publish the visible copy targets.
pub(super) fn draw_copy_badges(
    visible_lines: &mut [Line<'static>],
    view: &VisibleTranscript<'_>,
    badge_assignments: Vec<(usize, char)>,
    mut visible_copy_targets: Vec<VisibleCopyTarget>,
    copy_badge_ui: &CopyBadgeUiState,
    copy_badge_now: std::time::Instant,
) {
    let VisibleTranscript {
        content_area,
        scroll,
        visible_end,
        ..
    } = *view;
    for (badge_line, key) in badge_assignments {
        if badge_line < scroll || badge_line >= visible_end {
            continue;
        }
        let rel_idx = badge_line - scroll;
        if let Some(line) = visible_lines.get_mut(rel_idx) {
            let reserved = copy_badge_reserved_width(key, copy_badge_ui, copy_badge_now);
            let max_content_width = (content_area.width as usize).saturating_sub(reserved);
            // Trims trailing spaces so the badge sits exactly one separator
            // space after the content; ends with a dim ellipsis when the
            // content genuinely has to be cut.
            truncate_line_for_copy_badge(line, max_content_width);
            line.spans.push(Span::raw(" "));

            let alt_style = if copy_badge_ui.alt_is_active(copy_badge_now) {
                Style::default().fg(queued_color()).bold()
            } else {
                Style::default().fg(dim_color())
            };
            let shift_style = if copy_badge_ui.shift_is_active(copy_badge_now) {
                Style::default().fg(queued_color()).bold()
            } else {
                Style::default().fg(dim_color())
            };
            let key_style = if copy_badge_ui.key_is_active(key, copy_badge_now) {
                Style::default().fg(accent_color()).bold()
            } else {
                Style::default().fg(dim_color())
            };

            if let Some(success) = copy_badge_ui.feedback_for_key(key, copy_badge_now) {
                let feedback_style = if success {
                    Style::default().fg(ai_color()).bold()
                } else {
                    Style::default().fg(Color::Red).bold()
                };
                let feedback_text = if success {
                    "✓ Copied!"
                } else {
                    "✗ Copy failed"
                };
                line.spans.push(Span::styled(feedback_text, feedback_style));
                line.spans.push(Span::raw(" "));
            }

            let shortcut_start = line.width();

            line.spans
                .extend(shortcut_badge_spans(key, alt_style, shift_style, key_style));

            let final_width = line.width();
            let aligned_x = match line.alignment.unwrap_or(Alignment::Left) {
                Alignment::Center => content_area
                    .x
                    .saturating_add(content_area.width.saturating_sub(final_width as u16) / 2),
                Alignment::Right => content_area
                    .x
                    .saturating_add(content_area.width.saturating_sub(final_width as u16)),
                Alignment::Left => content_area.x,
            };
            if let Some(target) = visible_copy_targets
                .iter_mut()
                .find(|target| target.key.eq_ignore_ascii_case(&key))
            {
                target.badge_rect = Some(Rect {
                    x: aligned_x.saturating_add(shortcut_start as u16),
                    y: content_area.y.saturating_add(rel_idx as u16),
                    width: final_width.saturating_sub(shortcut_start) as u16,
                    height: 1,
                });
            }
        }
    }
    set_visible_copy_targets(visible_copy_targets);
}
