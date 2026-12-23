// Purpose: Find the frame borders around formulas so that a selection can leave them out.
// Invariants: Only the frame of a math copy target counts as border.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/copy_selection/frame_chrome.rs
// ├── crates/jcode-tui-core/src/copy_selection.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// └── crates/jcode-tui/src/tui/ui/display_width.rs
use super::super::display_width::line_display_width;
use super::super::{CopyViewportData, CopyViewportSnapshot};

/// How frame chrome on one raw line is treated when it is part of a selection.
#[derive(Clone, Copy)]
pub(super) enum FrameChrome {
    /// A `│ ` gutter of this display width precedes the content.
    Gutter(usize),
    /// A `┌─ label` / `└─` border row with no content of its own.
    Border,
}

/// Frame chrome for the raw lines a selection touches, keyed by raw line.
///
/// Code blocks, quotes and text math frames are drawn with a `│ ` gutter and
/// (for frames) `┌─` / `└─` border rows. None of that is content, so a
/// selection copies the text inside the frame, the same text its copy badge
/// would give for the whole block.
pub(super) fn frame_chrome_for_selection(
    snapshot: &CopyViewportSnapshot,
    start: crate::tui::CopySelectionPoint,
    end: crate::tui::CopySelectionPoint,
) -> Vec<(usize, FrameChrome)> {
    use jcode_tui_markdown::CopyTargetKind;
    let CopyViewportData::ChatFrame { prepared } = &snapshot.data else {
        return Vec::new();
    };
    let mut chrome = Vec::new();
    for target in prepared.copy_targets.iter() {
        let framed = match &target.kind {
            CopyTargetKind::CodeBlock { .. } | CopyTargetKind::Math { .. } => true,
            CopyTargetKind::Blockquote => false,
            CopyTargetKind::Error | CopyTargetKind::ToolOutput => continue,
        };
        let first = target.start_line.max(start.abs_line);
        let last = target.end_line.min(end.abs_line.saturating_add(1));
        for abs_line in first..last {
            let Some(map) = snapshot.wrapped_line_map(abs_line) else {
                continue;
            };
            if chrome.last().is_some_and(|(raw, _)| *raw == map.raw_line) {
                continue;
            }
            let Some(text) = snapshot.raw_plain_line(map.raw_line) else {
                continue;
            };
            let body = text.trim_start();
            let entry = if framed && (body.starts_with("┌─") || body.starts_with("└─")) {
                FrameChrome::Border
            } else {
                let mut rest = body;
                while let Some(next) = rest.strip_prefix("│ ") {
                    rest = next;
                    if framed {
                        break;
                    }
                }
                if rest == "│" {
                    rest = "";
                }
                if rest.len() == body.len() {
                    continue;
                }
                FrameChrome::Gutter(line_display_width(text) - line_display_width(rest))
            };
            chrome.push((map.raw_line, entry));
        }
    }
    chrome.sort_by_key(|(raw, _)| *raw);
    chrome
}

pub(super) fn frame_chrome_at(
    chrome: &[(usize, FrameChrome)],
    raw_line: usize,
) -> Option<FrameChrome> {
    match chrome.binary_search_by_key(&raw_line, |(raw, _)| *raw) {
        Ok(index) => Some(chrome[index].1),
        // A missing chrome row is ordinary content, not a lookup failure.
        Err(_) => None,
    }
}
