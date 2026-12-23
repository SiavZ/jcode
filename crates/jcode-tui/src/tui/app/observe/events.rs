// Purpose: Update the observe page, invalidated caches and todo gate notices after tools run.
// Invariants: Keep the page attached only when enabled and preserve unrelated panel pages.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/observe/events.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels_apply.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/observe/events.rs
// └── crates/jcode-tui/src/tui/app/observe.rs
use super::super::{App, DisplayMessage};
use super::*;

impl App {
    /// Absolute paths the agent edited this session, for the Changes widget.
    /// Derived from the transcript's edit-style tool calls so it also covers
    /// resumed and remote sessions; recomputed only when messages change.
    pub(in crate::tui::app) fn agent_edited_paths(
        &self,
    ) -> std::sync::Arc<std::collections::HashSet<std::path::PathBuf>> {
        let version = self.display_messages_version;
        if let Some((cached_version, set)) = self.agent_edited_cache.borrow().as_ref()
            && *cached_version == version
        {
            return set.clone();
        }
        let working_dir = self.session.working_dir.as_deref();
        let set: std::collections::HashSet<std::path::PathBuf> = self
            .display_messages
            .iter()
            .filter_map(|m| m.tool_data.as_ref())
            .flat_map(|tool| {
                crate::tui::info_widget::edited_paths_from_tool_call(&tool.name, &tool.input)
            })
            .map(|p| crate::tui::info_widget::resolve_edited_path(&p, working_dir))
            .collect();
        let set = std::sync::Arc::new(set);
        *self.agent_edited_cache.borrow_mut() = Some((version, set.clone()));
        set
    }

    pub(in crate::tui::app) fn observe_mode_enabled(&self) -> bool {
        self.observe_mode_enabled
    }

    fn should_observe_tool(&self, tool_call: &ToolCall) -> bool {
        self.observe_mode_enabled && !is_noise_tool(&tool_call.name)
    }

    pub(in crate::tui::app) fn set_observe_mode_enabled(&mut self, enabled: bool, focus: bool) {
        if enabled && focus {
            self.side_panel_user_hidden = false;
            self.side_panel_explicit_hidden = false;
        }
        self.observe_mode_enabled = enabled;
        let mut snapshot = self.snapshot_without_observe();
        if enabled {
            if self.observe_page_markdown.trim().is_empty() {
                self.observe_page_markdown = observe_placeholder_markdown();
                self.observe_page_updated_at_ms = now_ms();
            }
            snapshot = self.decorate_side_panel_with_observe(snapshot, focus);
        } else if snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = self
                .last_side_panel_focus_id
                .clone()
                .filter(|id| snapshot.pages.iter().any(|page| page.id == *id))
                .or_else(|| snapshot.pages.first().map(|page| page.id.clone()));
        }
        self.apply_side_panel_snapshot(snapshot);
    }

    pub(in crate::tui::app) fn observe_tool_call(&mut self, tool_call: &ToolCall) {
        if !self.should_observe_tool(tool_call) {
            return;
        }
        self.observe_page_markdown = build_observe_tool_call_markdown(tool_call);
        self.observe_page_updated_at_ms = now_ms();
        self.refresh_observe_page();
    }

    pub(in crate::tui::app) fn observe_tool_result(
        &mut self,
        tool_call: &ToolCall,
        output: &str,
        is_error: bool,
        title: Option<&str>,
    ) {
        if !self.should_observe_tool(tool_call) {
            return;
        }
        self.observe_page_markdown =
            build_observe_tool_result_markdown(tool_call, output, is_error, title);
        self.observe_page_updated_at_ms = now_ms();
        self.refresh_observe_page();
    }

    /// React to a completed tool by forcing the info-widget caches it may have
    /// dirtied to refetch on the next frame, instead of waiting out their TTLs.
    ///
    /// The info widget's git-status panel is stale-while-revalidate
    /// caches (5s / 1s TTL). The agent's own tools are exactly what mutate those
    /// underlying sources, so without an explicit nudge the widget would show the
    /// repo/todo state from *before* the tool ran for a full TTL. This keeps the
    /// SWR perf benefit (no synchronous git/disk work on the render path) while
    /// making self-inflicted staleness self-correct immediately: the next read
    /// returns the last value and kicks a background refresh.
    ///
    /// Called unconditionally on every tool completion (local and remote paths),
    /// independent of observe mode. Tool names are matched leniently because the
    /// same logical tool surfaces under several aliases (e.g. `bash`/`shell`,
    /// `write`/`write_file`).
    pub(in crate::tui::app) fn note_tool_completed(
        &mut self,
        tool_call: &ToolCall,
        is_error: bool,
    ) {
        if is_error {
            // A failed tool did not change the working tree or todos.
            return;
        }

        let name = tool_call.name.to_ascii_lowercase();

        // Any filesystem- or repo-mutating tool can change git status (branch,
        // staged/modified/untracked counts). `batch` can wrap any of these, so
        // treat it as potentially mutating too.
        let mutates_repo = matches!(
            name.as_str(),
            "bash"
                | "shell"
                | "shell_exec"
                | "write"
                | "write_file"
                | "edit"
                | "edit_file"
                | "multiedit"
                | "patch"
                | "apply_patch"
                | "replace"
                | "batch"
                | "run_shell"
        );
        if mutates_repo {
            super::super::helpers::invalidate_git_info_cache();
        }

        // The todo tool rewrites the per-session todo list.
        if (name == "todo" || name == "todowrite" || name == "todo_write")
            && let Some(session_id) = self.active_client_session_id().map(str::to_string)
        {
            super::super::helpers::invalidate_todos_cache(&session_id);
            self.request_remote_todos_refresh_soon();
            // Local sessions also receive TodoUpdated, while remote sessions only
            // observe the completed tool call. Refresh here as well so both paths
            // adopt the same todo-derived title that /resume displays.
            self.update_terminal_title();
            // Long-task subscribe nudge: arms while incomplete todos exist,
            // fires once when a 1h+ batch completes with quality gates passed.
            self.note_todo_update_for_subscribe_nudge(&session_id);
        }

        // The schedule tool queues/cancels ambient tasks, which the ambient panel
        // surfaces (queue count, next wake).
        if name == "schedule" {
            super::super::helpers::invalidate_ambient_info_cache();
        }
    }

    /// Surface private todo quality-gate decisions to the user without exposing
    /// their numeric thresholds to the model or the transcript.
    pub(in crate::tui::app) fn note_todo_gate_result(
        &mut self,
        tool_call: &ToolCall,
        output: &str,
        is_error: bool,
    ) {
        if let Some(notice) = todo_gate_notice(&tool_call.name, output, is_error) {
            self.push_display_message(DisplayMessage::system(notice));
        }
    }

    pub(in crate::tui::app) fn decorate_side_panel_with_observe(
        &self,
        mut snapshot: SidePanelSnapshot,
        focus_observe: bool,
    ) -> SidePanelSnapshot {
        snapshot.pages.retain(|page| page.id != OBSERVE_PAGE_ID);
        snapshot.pages.push(self.observe_page());
        snapshot.pages.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        if focus_observe || snapshot.focused_page_id.is_none() {
            snapshot.focused_page_id = Some(OBSERVE_PAGE_ID.to_string());
        }
        snapshot
    }

    pub(in crate::tui::app) fn snapshot_without_observe(&self) -> SidePanelSnapshot {
        let mut snapshot = self.side_panel.clone();
        snapshot.pages.retain(|page| page.id != OBSERVE_PAGE_ID);
        if snapshot.focused_page_id.as_deref() == Some(OBSERVE_PAGE_ID) {
            snapshot.focused_page_id = None;
        }
        snapshot
    }

    fn refresh_observe_page(&mut self) {
        if !self.observe_mode_enabled {
            return;
        }

        let focus_observe = self.side_panel.focused_page_id.as_deref() == Some(OBSERVE_PAGE_ID);
        let snapshot =
            self.decorate_side_panel_with_observe(self.snapshot_without_observe(), focus_observe);
        self.apply_side_panel_snapshot(snapshot);
    }

    fn observe_page(&self) -> SidePanelPage {
        SidePanelPage {
            id: OBSERVE_PAGE_ID.to_string(),
            title: OBSERVE_PAGE_TITLE.to_string(),
            file_path: "observe://latest-context".to_string(),
            format: SidePanelPageFormat::Markdown,
            pdf_data: None,
            source: SidePanelPageSource::Ephemeral,
            content: if self.observe_page_markdown.trim().is_empty() {
                observe_placeholder_markdown()
            } else {
                self.observe_page_markdown.clone()
            },
            updated_at_ms: self.observe_page_updated_at_ms.max(1),
        }
    }
}
