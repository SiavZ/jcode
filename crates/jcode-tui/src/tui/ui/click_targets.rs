// Purpose: Find the link, sign-in label, image or swarm row under a screen position.
// Invariants: Read the recorded snapshot and prepared frame only. A position outside a target returns none.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/click_targets.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/copy_queries.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/display_width.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// └── external: serde_json [runtime]
use super::*;

pub(crate) fn link_target_from_screen(column: u16, row: u16) -> Option<String> {
    let point = copy_point_from_screen(column, row)?;
    // Clicking a URL you are still composing should reposition the caret, not
    // open the link; only transcript/side-pane links are click-to-open.
    if point.pane == crate::tui::CopySelectionPane::Input {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(point.pane)?;
    link_target_from_snapshot(&snapshot, point)
}

fn find_oauth_sign_in_label_span(text: &str) -> Option<(usize, usize)> {
    let mut search_from = 0;
    while let Some(rel_start) = text[search_from..].find("Open ") {
        let start_byte = search_from + rel_start;
        let after_open = &text[start_byte + "Open ".len()..];
        if let Some(rel_end) = after_open.find(" sign-in") {
            let end_byte = start_byte + "Open ".len() + rel_end + " sign-in".len();
            let start_col = line_display_width(&text[..start_byte]);
            let label_width = line_display_width(&text[start_byte..end_byte]);
            return Some((start_col, start_col + label_width));
        }
        search_from = start_byte + "Open ".len();
    }
    None
}

/// Short OAuth link labels resolve against the source card, not a printed URL.
pub(crate) fn oauth_login_link_message_from_screen(column: u16, row: u16) -> Option<usize> {
    let point = copy_point_from_screen(column, row)?;
    if point.pane != crate::tui::CopySelectionPane::Chat {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(point.pane)?;
    let text = snapshot.wrapped_plain_line(point.abs_line)?;
    let (start, end) = find_oauth_sign_in_label_span(text)?;
    if point.column < start || point.column >= end {
        return None;
    }
    match &snapshot.data {
        CopyViewportData::ChatFrame { prepared } => prepared.message_index_at_line(point.abs_line),
        CopyViewportData::Dense { .. } => None,
    }
}

/// If a screen click landed on an inline-image label line, return the image
/// id so the caller can cycle that image's size. The label line is short and
/// single purpose (there is no visible expand badge anymore), so the whole
/// line acts as the click target alongside the image body itself.
pub(crate) fn inline_image_expand_target_from_screen(column: u16, row: u16) -> Option<u64> {
    let point = copy_point_from_screen(column, row)?;
    let snapshot = copy_snapshot_for_pane(point.pane)?;
    snapshot.inline_image_id_for_label_line(point.abs_line)
}

/// Return the transcript message index only for clicks on the trailing toggle
/// badge. The summary and the empty cells after the badge stay selectable.
pub(crate) fn swarm_expand_target_from_screen(column: u16, row: u16) -> Option<usize> {
    let point = copy_point_from_screen(column, row)?;
    if point.pane != crate::tui::CopySelectionPane::Chat {
        return None;
    }
    let snapshot = copy_snapshot_for_pane(point.pane)?;
    let prepared = match &snapshot.data {
        CopyViewportData::ChatFrame { prepared } => prepared.clone(),
        CopyViewportData::Dense { .. } => return None,
    };
    let text = snapshot.wrapped_plain_line(point.abs_line)?;
    let trimmed = text.trim_end();
    let badge_columns = [
        messages::SWARM_EXPAND_BADGE,
        messages::SWARM_COLLAPSE_BADGE,
        messages::SWARM_DIFF_EXPAND_BADGE,
        messages::SWARM_DIFF_COLLAPSE_BADGE,
    ]
    .into_iter()
    .find_map(|badge| {
        let prefix = trimmed.strip_suffix(badge)?;
        let start = line_display_width(prefix);
        Some(start..start + line_display_width(badge))
    })?;
    if !badge_columns.contains(&point.column) {
        return None;
    }
    prepared.message_index_at_line(point.abs_line)
}

/// If a screen click landed on the rendered body of an inline image (its
/// placeholder rows), return the image id so the caller can cycle that image's
/// size. Together with the label-line hit-test this makes the whole picture
/// clickable.
/// The hit-region is bounded by the image's rendered width (`region.width`,
/// which includes the 2-cell left border), shifted right when `centered` mode
/// horizontally centers the drawn pixels, so clicks in empty space beside a
/// narrow image stay inert.
pub(crate) fn inline_image_body_target_from_screen(
    column: u16,
    row: u16,
    centered: bool,
) -> Option<u64> {
    let point = copy_point_from_screen(column, row)?;
    let snapshot = copy_snapshot_for_pane(point.pane)?;
    let prepared = match &snapshot.data {
        CopyViewportData::ChatFrame { prepared } => prepared,
        CopyViewportData::Dense { .. } => return None,
    };
    let region = prepared.image_regions.iter().find(|region| {
        region.render == jcode_tui_messages::ImageRegionRender::Fit
            && point.abs_line >= region.abs_line_idx
            && point.abs_line < region.end_line
    })?;
    let area = snapshot.content_area;
    let rel_col = column.saturating_sub(area.x);
    // `width == 0` means unknown; treat the rows as fully occupied then.
    let width = if region.width == 0 {
        area.width
    } else {
        region.width.min(area.width)
    };
    // Centered mode draws the border at the left edge but centers the image
    // pixels; accept the full band from the border through the image's right
    // edge so both the border and the picture are clickable.
    let right_edge = if centered {
        let offset = area.width.saturating_sub(width) / 2;
        offset.saturating_add(width)
    } else {
        width
    };
    (rel_col < right_edge).then_some(region.hash)
}

/// Debug dump of the live chat snapshot's inline-image regions plus the screen
/// coordinates of each visible label line (the click target that cycles the
/// image size), so external drivers (debug socket) can compute real click
/// targets against the running TUI.
pub(crate) fn debug_chat_image_regions_json() -> String {
    let Some(snapshot) = copy_snapshot_for_pane(crate::tui::CopySelectionPane::Chat) else {
        return "{\"error\":\"no chat snapshot\"}".to_string();
    };
    let prepared = match &snapshot.data {
        CopyViewportData::ChatFrame { prepared } => prepared.clone(),
        CopyViewportData::Dense { .. } => {
            return "{\"error\":\"dense snapshot (no image regions)\"}".to_string();
        }
    };
    let area = snapshot.content_area;
    let regions: Vec<serde_json::Value> = prepared
        .image_regions
        .iter()
        .map(|region| {
            let label_line = region.abs_line_idx.saturating_sub(1);
            let label_text = snapshot.wrapped_plain_line(label_line).unwrap_or("");
            let label_visible = label_line >= snapshot.scroll && label_line < snapshot.visible_end;
            // The whole label line is clickable now; report its first cell as
            // the badge coordinate so existing drivers keep working.
            let badge_screen = label_visible.then(|| {
                let rel_row = label_line - snapshot.scroll;
                let left_margin = snapshot.left_margins.get(rel_row).copied().unwrap_or(0);
                serde_json::json!({
                    "col": area.x as usize + left_margin as usize,
                    "row": area.y as usize + rel_row,
                })
            });
            serde_json::json!({
                "hash": region.hash,
                "render": format!("{:?}", region.render),
                "abs_line_idx": region.abs_line_idx,
                "end_line": region.end_line,
                "rows": region.height,
                "cols": region.width,
                "label_line": label_line,
                "label_text": label_text,
                "label_visible": label_visible,
                "badge_screen": badge_screen,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "scroll": snapshot.scroll,
        "visible_end": snapshot.visible_end,
        "content_area": {
            "x": area.x, "y": area.y, "width": area.width, "height": area.height,
        },
        "image_regions": regions,
    }))
    .unwrap_or_else(|_| "{}".to_string())
}
