// Purpose: Apply cached and fresh lists, restore selection and scroll, refresh presence and resolve Enter targets.
// Invariants: Reset stale references before rebuilding. Preserve explicit choices and apply the configured alternate action only with Control.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// └── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
//! Keep explicit session choices intact across asynchronous list refreshes.

use super::*;

impl SessionPicker {
    pub(super) fn toggle_selected_session(&mut self) {
        let Some(session_id) = self.selected_session().map(|session| session.id.clone()) else {
            return;
        };
        self.user_selection_intent = true;
        self.search_selection.stop();
        if !self.selected_session_ids.insert(session_id.clone()) {
            self.selected_session_ids.remove(&session_id);
        }
    }

    pub(super) fn apply_session_list_update(&mut self, update: SessionListUpdate) -> Result<bool> {
        let (sessions, finished) = match update {
            SessionListUpdate::Cached(sessions) => (sessions, false),
            SessionListUpdate::Fresh(sessions) => (sessions?, true),
            SessionListUpdate::CloudUnavailable(warning) => {
                self.set_cloud_warning(warning);
                return Ok(false);
            }
        };
        self.reseed_resume_grouped(sessions.0, sessions.1);
        Ok(finished)
    }

    pub(crate) fn reseed_resume_grouped(
        &mut self,
        server_groups: Vec<ServerGroup>,
        orphan_sessions: Vec<SessionInfo>,
    ) {
        // An untouched cached highlight must not suppress the project default.
        // Typed searches and explicit navigation keep their target and filter.
        let apply_project_default = !self.user_selection_intent && self.search_query.is_empty();
        self.reseed_grouped(server_groups, orphan_sessions);
        if apply_project_default {
            self.apply_resume_project_scope_default();
        }
    }
}

impl SessionPicker {
    /// Periodically re-snapshot live presence while the picker is on screen so
    /// working/ready badges track reality. Rebuilds the list when the Active
    /// view is showing and membership or streaming state changed (a session
    /// finished its turn, went idle, or exited). Returns true when anything
    /// changed so callers can redraw.
    pub fn maybe_refresh_live_presence(&mut self) -> bool {
        if self.loading_message.is_some() {
            return false;
        }
        let cloud_changed = self.maybe_refresh_cloud_presence();
        let due = self
            .live_presence_refreshed_at
            .is_none_or(|at| at.elapsed() >= LIVE_PRESENCE_REFRESH_INTERVAL);
        if !due {
            return cloud_changed;
        }
        let before = std::mem::take(&mut self.live_presence);
        let closures_before = std::mem::take(&mut self.recent_window_closures);
        self.refresh_live_presence();
        let closures_changed = closures_before != self.recent_window_closures;
        let changed = before != self.live_presence || closures_changed;
        if closures_changed || (changed && self.filter_mode == SessionFilterMode::Active) {
            self.rebuild_items();
        }
        changed || cloud_changed
    }

    #[cfg(test)]
    pub(crate) fn filter_mode_for_test(&self) -> SessionFilterMode {
        self.filter_mode
    }

    /// Test-only: inject a synthetic live-presence snapshot so Active-view
    /// behavior can be exercised without real processes. Marks the snapshot as
    /// just-refreshed so the periodic refresh does not immediately overwrite it.
    #[cfg(test)]
    pub(crate) fn set_live_presence_for_test(
        &mut self,
        presences: Vec<crate::session::SessionPresence>,
    ) {
        self.live_presence = presences
            .into_iter()
            .map(|presence| (presence.session_id.clone(), presence))
            .collect();
        self.live_presence_refreshed_at = Some(std::time::Instant::now());
        self.rebuild_items();
    }

    /// Replace the backing session data in place while preserving the user's
    /// current view state: the highlighted session (by id), preview scroll, list
    /// scroll, search query/mode, filter, focused pane, test-session visibility,
    /// and multi-select set. Used by the background `/resume` refresh so the
    /// freshly loaded list does not yank the picker out from under the user
    /// (which previously reset their selection, scroll, and search every time the
    /// async load completed a second or two after opening).
    pub fn reseed_grouped(
        &mut self,
        mut server_groups: Vec<ServerGroup>,
        mut orphan_sessions: Vec<SessionInfo>,
    ) {
        // Remember what the user was looking at so we can restore it after the
        // data swap + item rebuild.
        let selected_id = self.selected_session().map(|session| session.id.clone());
        let preview_scroll = self.scroll_offset;
        let auto_scroll_preview = self.auto_scroll_preview;
        let list_offset = self.list_state.offset();

        self.reconcile_refreshed_previews(&mut server_groups, &mut orphan_sessions);

        let hidden_test_count: usize = server_groups
            .iter()
            .flat_map(|g| g.sessions.iter())
            .chain(orphan_sessions.iter())
            .filter(|s| s.is_debug)
            .count();

        let all_for_crash: Vec<SessionInfo> = server_groups
            .iter()
            .flat_map(|g| g.sessions.iter())
            .chain(orphan_sessions.iter())
            .cloned()
            .collect();
        self.crashed_sessions = crashed_sessions_from_all_sessions(&all_for_crash);
        self.crashed_session_ids = self
            .crashed_sessions
            .as_ref()
            .map_or_else(HashSet::new, |info| {
                info.session_ids.iter().cloned().collect()
            });

        let (all_sessions, all_orphan_sessions) = if server_groups.is_empty() {
            (orphan_sessions, Vec::new())
        } else {
            (Vec::new(), orphan_sessions)
        };
        transcript_search::prefetch_recent(
            all_sessions
                .iter()
                .chain(all_orphan_sessions.iter())
                .chain(server_groups.iter().flat_map(|g| g.sessions.iter())),
        );
        self.all_sessions = all_sessions;
        self.all_server_groups = server_groups;
        self.all_orphan_sessions = all_orphan_sessions;
        self.preview_fingerprints.get_mut().clear();
        self.hidden_test_count = hidden_test_count;
        self.loading_message = None;
        self.transcript_search.restart_for_refreshed_list();
        // Invalidate the cached search pass so the rebuild re-evaluates matches
        // against the new data instead of stale session refs.
        self.cached_search_query.clear();
        self.cached_search_refs.clear();
        // Clear the stale selection/items before rebuilding: the old
        // `visible_sessions` refs index into the just-replaced backing arrays, so
        // `rebuild_items`' own "preserve selection" lookup would resolve them
        // against mismatched data (causing index drift when the refreshed list is
        // reordered). We restore the selection explicitly, by id, afterwards.
        self.list_state.select(None);
        self.items.clear();
        self.visible_sessions.clear();
        self.item_to_session.clear();

        self.refresh_live_presence();
        self.rebuild_items();

        // Restore the highlighted session by id (not index) so it follows the
        // session across a reordered/extended refresh.
        let restored = selected_id
            .as_deref()
            .filter(|_| !self.search_selection.following())
            .and_then(|id| self.find_item_index_for_session_id(id));
        if let Some(idx) = restored {
            self.list_state.select(Some(idx));
        } else {
            self.list_state
                .select(self.item_to_session.iter().position(|x| x.is_some()));
        }

        // Restore the user's scroll position only when their selection survived
        // the refresh so the view feels stable; otherwise fall back to the
        // rebuild's defaults.
        let still_selected = selected_id
            .as_deref()
            .and_then(|id| self.selected_session().map(|s| s.id == id))
            .unwrap_or(false);
        if still_selected {
            self.scroll_offset = preview_scroll;
            // A refresh can land before the initial transcript has loaded.
            // Preserve the pending jump to its latest messages, not just the
            // placeholder's zero offset.
            self.auto_scroll_preview = auto_scroll_preview;
            *self.list_state.offset_mut() = list_offset;
        }
    }

    pub(super) fn selection_result_for_enter(
        &self,
        targets: Vec<ResumeTarget>,
        modifiers: KeyModifiers,
    ) -> PickerResult {
        saved_placement::SavedPlacement::record_picks(
            targets
                .iter()
                .filter_map(|target| self.session_for_target(target))
                .filter(|session| session.saved)
                .map(|session| session.id.clone()),
        );
        let configured = crate::config::config().keybindings.session_picker_enter;
        let action = if modifiers.contains(KeyModifiers::CONTROL) {
            configured.alternate()
        } else {
            configured
        };
        match action {
            crate::config::SessionPickerResumeAction::NewTerminal => {
                PickerResult::SelectedInNewTerminal(targets)
            }
            crate::config::SessionPickerResumeAction::CurrentTerminal => {
                PickerResult::SelectedInCurrentTerminal(targets)
            }
        }
    }

    pub(crate) fn set_cloud_warning(&mut self, warning: String) {
        self.cloud_warning = Some(warning);
    }
}
