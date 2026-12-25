use super::*;

/// Rows for the first line of an expanded message, with `badge` at the end of the last one.
///
/// The transcript wraps rows at spaces, which would split "▾ hide" in two, and the click
/// target needs it whole. Wrap here instead, with room for the badge.
pub(super) fn rows_ending_with(
    badge: Span<'static>,
    spans: Vec<Span<'static>>,
    width: usize,
) -> Vec<Line<'static>> {
    let text_width = width.saturating_sub(badge.width()).max(1);
    let mut rows = markdown::wrap_line(Line::from(spans), text_width);
    if let Some(row) = rows.last_mut() {
        row.spans.push(badge);
    }
    rows
}
