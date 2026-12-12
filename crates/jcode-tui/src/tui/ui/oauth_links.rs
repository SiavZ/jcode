//! Purpose: bind terminal Ctrl+click on OAuth glyphs to their complete sign-in URL.
use super::*;
use unicode_width::UnicodeWidthStr;

pub(crate) fn apply_native_oauth_links(buffer: &mut Buffer, app: &dyn TuiState) {
    if app.dialog().is_some() {
        return;
    }
    let targets: HashMap<_, _> = app
        .display_messages()
        .iter()
        .enumerate()
        .filter(|(_, message)| is_oauth_login_progress_card(message))
        .filter_map(|(index, message)| {
            let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&message.content)?;
            let (_, target) = parsed.body.lines().find_map(parse_oauth_sign_in_link)?;
            // Do not allow terminal controls to escape the OSC payload.
            if target
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace())
                || !::url::Url::parse(target).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
                })
            {
                return None;
            }
            Some((index, target))
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    let Some(snapshot) = copy_snapshot_for_pane(crate::tui::CopySelectionPane::Chat) else {
        return;
    };
    let CopyViewportData::ChatFrame { prepared } = &snapshot.data else {
        return;
    };
    let area = snapshot.content_area.intersection(*buffer.area());
    for row in area.y..area.bottom() {
        for column in area.x..area.right() {
            let Some(cell) = buffer.cell((column, row)) else {
                continue;
            };
            if cell.skip
                || !cell.modifier.contains(Modifier::UNDERLINED)
                || cell.symbol().chars().any(char::is_control)
            {
                continue;
            }
            let Some(point) = copy_point_from_snapshot(&snapshot, column, row) else {
                continue;
            };
            let Some(target) = prepared
                .message_index_at_line(point.abs_line)
                .and_then(|index| targets.get(&index))
            else {
                continue;
            };
            let glyph = cell.symbol();
            let Some(text) = snapshot.wrapped_plain_line(point.abs_line) else {
                continue;
            };
            if display_width::display_col_slice(text, point.column, point.column + glyph.width())
                != glyph
            {
                continue;
            }
            if oauth_login_link_message_from_screen(column, row).is_none()
                && link_target_from_screen_with_state(column, row, app).as_deref() != Some(*target)
            {
                continue;
            }
            // Each diffed cell opens/closes independently; URI changes also change the buffer.
            let symbol = format!("\x1b]8;;{target}\x1b\\{glyph}\x1b]8;;\x1b\\");
            buffer[(column, row)].set_symbol(&symbol);
        }
    }
}
