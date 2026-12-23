// Purpose: Update the split view cache and attach or remove its panel page.
// Invariants: Respect display and stream changes and preserve focus on unrelated pages.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/split_view/panel.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// └── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/split_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// └── crates/jcode-tui/src/tui/app/split_view/command.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn split_view_enabled(&self) -> bool {
        self.split_view_enabled
    }

    pub(in crate::tui::app) fn set_split_view_enabled(&mut self, enabled: bool, focus: bool) {
        if enabled && focus {
            self.side_panel_user_hidden = false;
            self.side_panel_explicit_hidden = false;
        }
        self.split_view_enabled = enabled;
        if enabled {
            self.refresh_split_view_cache(true);
        } else {
            self.clear_split_view_cache();
        }

        let mut snapshot = self.snapshot_without_split_view();
        if enabled {
            snapshot = self.decorate_side_panel_with_split_view(snapshot, focus);
        } else if snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = self
                .last_side_panel_focus_id
                .clone()
                .filter(|id| snapshot.pages.iter().any(|page| page.id == *id))
                .or_else(|| snapshot.pages.first().map(|page| page.id.clone()));
        }
        self.apply_side_panel_snapshot(snapshot);
    }

    pub(in crate::tui::app) fn decorate_side_panel_with_split_view(
        &self,
        mut snapshot: SidePanelSnapshot,
        focus_split_view: bool,
    ) -> SidePanelSnapshot {
        if !self.split_view_enabled {
            return snapshot;
        }

        snapshot.pages.retain(|page| page.id != SPLIT_VIEW_PAGE_ID);
        snapshot.pages.push(self.split_view_page());
        snapshot.pages.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if focus_split_view || snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = Some(SPLIT_VIEW_PAGE_ID.to_string());
        }
        snapshot
    }

    pub(in crate::tui::app) fn snapshot_without_split_view(&self) -> SidePanelSnapshot {
        let mut snapshot = self.side_panel.clone();
        snapshot.pages.retain(|page| page.id != SPLIT_VIEW_PAGE_ID);
        if snapshot.focused_page_id.as_deref() == Some(SPLIT_VIEW_PAGE_ID) {
            snapshot.focused_page_id = None;
        }
        snapshot
    }

    pub(in crate::tui::app) fn refresh_split_view_if_needed(&mut self) {
        if !self.split_view_enabled {
            return;
        }
        let changed = self.refresh_split_view_cache(false);
        if !changed {
            return;
        }
        self.refresh_split_view_page();
    }

    fn clear_split_view_cache(&mut self) {
        self.split_view_markdown.clear();
        self.split_view_markdown.shrink_to_fit();
        self.split_view_updated_at_ms = now_ms();
        self.split_view_rendered_display_version = 0;
        self.split_view_rendered_streaming_hash = 0;
    }

    fn refresh_split_view_page(&mut self) {
        if !self.split_view_enabled {
            return;
        }

        let focus_split_view =
            self.side_panel.focused_page_id.as_deref() == Some(SPLIT_VIEW_PAGE_ID);
        let snapshot = self.decorate_side_panel_with_split_view(
            self.snapshot_without_split_view(),
            focus_split_view,
        );
        self.apply_side_panel_snapshot(snapshot);
    }

    fn refresh_split_view_cache(&mut self, force: bool) -> bool {
        let streaming_hash = hash_str(&self.streaming.streaming_text);
        if !force
            && self.split_view_rendered_display_version == self.display_messages_version
            && self.split_view_rendered_streaming_hash == streaming_hash
        {
            return false;
        }

        self.split_view_markdown = build_split_view_markdown(self);
        self.split_view_updated_at_ms = now_ms();
        self.split_view_rendered_display_version = self.display_messages_version;
        self.split_view_rendered_streaming_hash = streaming_hash;
        true
    }

    fn split_view_page(&self) -> SidePanelPage {
        SidePanelPage {
            id: SPLIT_VIEW_PAGE_ID.to_string(),
            title: SPLIT_VIEW_TITLE.to_string(),
            file_path: "split://chat-mirror".to_string(),
            format: SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: SidePanelPageSource::Ephemeral,
            content: if self.split_view_markdown.trim().is_empty() {
                split_view_placeholder_markdown()
            } else {
                self.split_view_markdown.clone()
            },
            updated_at_ms: self.split_view_updated_at_ms.max(1),
        }
    }
}
