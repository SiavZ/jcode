// Purpose: Format the side panel page list for command output.
// Invariants: List every page once and mark only the focused page.
// Outbound module/file tree:
// crates/jcode-base/src/side_panel/status.rs
// └── crates/jcode-side-panel-types/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-base/src/side_panel/status.rs
// └── crates/jcode-base/src/side_panel.rs
use super::SidePanelSnapshot;

pub fn status_output(snapshot: &SidePanelSnapshot) -> String {
    if snapshot.pages.is_empty() {
        return "Side panel: empty".to_string();
    }

    let focused = snapshot
        .focused_page()
        .map(|page| page.id.as_str())
        .unwrap_or("none");
    let mut out = format!(
        "Side panel: {} page{}\nFocused: {}\n",
        snapshot.pages.len(),
        if snapshot.pages.len() == 1 { "" } else { "s" },
        focused
    );

    for page in &snapshot.pages {
        let focus_marker = if snapshot.focused_page_id.as_deref() == Some(page.id.as_str()) {
            "*"
        } else {
            " "
        };
        out.push_str(&format!(
            "{} {} ({})\n  title: {}\n  source: {}\n  file: {}\n",
            focus_marker,
            page.id,
            page.format.as_str(),
            page.title,
            page.source.as_str(),
            page.file_path
        ));
    }

    out.trim_end().to_string()
}
