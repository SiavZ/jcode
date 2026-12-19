// Purpose: Rebuild filtered or grouped rows after search batches, scope changes and manual toggles.
// Invariants: Preserve held preview offsets and selected IDs while keeping search ranking independent of saved and server sections.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── external: chrono [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;
mod matching;
mod search_selection;
pub(super) use search_selection::SearchSelection;

impl SessionPicker {
    /// Commit the best evidence available when queued Enter completes or its
    /// time budget expires. This never restarts the auto-follow deadline.
    pub(super) fn rebuild_items_following(&mut self) {
        let selected = self.selected_session().map(|session| session.id.clone());
        let scroll = self.scroll_offset;
        let auto_scroll = self.auto_scroll_preview;
        self.cached_search_query.clear();
        self.cached_search_refs.clear();
        self.rebuild_items();
        self.list_state
            .select(self.item_to_session.iter().position(Option::is_some));
        if self.selected_session().map(|session| &session.id) == selected.as_ref() {
            self.scroll_offset = scroll;
            self.auto_scroll_preview = auto_scroll;
        } else {
            self.scroll_offset = 0;
            self.auto_scroll_preview = true;
        }
    }

    /// A running search has lasted long enough to be worth announcing.
    pub(super) fn search_busy_visible(&self) -> bool {
        self.transcript_search.pending() && self.search_selection.busy_visible()
    }

    /// Called once per rendered frame, so completed scans update results even
    /// when the user is not typing. Never wait for the worker on the UI thread.
    pub(super) fn poll_transcript_search(&mut self) {
        if std::mem::take(&mut self.search_edit_pending) {
            self.rebuild_items();
        }
        let changed = self.transcript_search.poll();
        // A search that ends without any result must still release held rows.
        let release = self.search_selection.holding() && !self.transcript_search.pending();
        if self
            .search_selection
            .publish_results(changed, self.transcript_search.pending())
            || release
        {
            let selected = self.selected_session().map(|session| session.id.clone());
            let preview_scroll = self.scroll_offset;
            let auto_scroll = self.auto_scroll_preview;
            self.cached_search_query.clear();
            self.cached_search_refs.clear();
            self.rebuild_items();
            if self.selected_session().map(|session| &session.id) == selected.as_ref() {
                self.scroll_offset = preview_scroll;
                self.auto_scroll_preview = auto_scroll;
            }
        }
    }

    /// Rebuild the items list based on current filters.
    pub(super) fn rebuild_items(&mut self) {
        self.search_edit_pending = false;
        let selected = self.selected_session().map(|session| session.id.clone());
        let (scroll, auto_scroll) = (self.scroll_offset, self.auto_scroll_preview);
        self.rebuild_items_inner();
        // Held rows keep their preview position too, so the pane does not
        // jump while the next results are still being computed.
        if self.search_selection.holding()
            && self.selected_session().map(|session| &session.id) == selected.as_ref()
        {
            self.scroll_offset = scroll;
            self.auto_scroll_preview = auto_scroll;
        }
    }

    fn rebuild_items_inner(&mut self) {
        let current_selected_id = self.selected_session().map(|session| session.id.clone());
        let show_test = self.show_test_sessions;
        let filter_mode = self.filter_mode;
        let search_query = self.search_query.clone();
        let mut selection = std::mem::take(&mut self.search_selection);
        selection.update_query(&search_query, || {
            self.visible_sessions
                .iter()
                .filter_map(|session_ref| Some(self.session_by_ref(*session_ref)?.id.clone()))
                .collect()
        });
        self.search_selection = selection;
        let was_holding = self.search_selection.holding();
        let search_matches = self.search_matched_session_refs(&search_query);
        // Focus the best match while following the query, and when held rows
        // give way to real results. Held rows themselves keep the selection.
        let holding = self.search_selection.holding();
        let focus_best = !holding
            && (self.search_selection.following()
                || (was_holding && self.search_selection.wants_focus()));
        let current_selected_id = current_selected_id.filter(|_| !focus_best);
        let filtered_refs = self.filtered_session_refs(&search_matches, show_test, filter_mode);

        self.items.clear();
        self.visible_sessions.clear();
        self.item_to_session.clear();

        // Search is one globally ranked list. Saved/server sections otherwise
        // promote weak matches over better hits and defeat the relevance sort.
        if filter_mode != SessionFilterMode::All || !search_query.trim().is_empty() {
            for session_ref in filtered_refs {
                self.push_visible_session(session_ref);
            }

            self.hidden_test_count =
                self.hidden_test_count_for_refs(&search_matches, show_test, filter_mode);

            let visible_ids = self.visible_session_ids();
            self.selected_session_ids
                .retain(|id| visible_ids.contains(id));

            let selected = current_selected_id
                .as_deref()
                .and_then(|id| self.find_item_index_for_session_id(id))
                .or_else(|| self.item_to_session.iter().position(|x| x.is_some()));
            self.list_state.select(selected);
            self.scroll_offset = 0;
            self.auto_scroll_preview = true;
            return;
        }

        let mut saved_sessions: Vec<SessionRef> = Vec::new();
        let mut saved_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

        // Put genuinely closed windows ahead of saved and server sections.
        // They still obey search, project, and debug visibility filters. Use
        // the same exclusion set as saved rows to avoid duplicate entries.
        if self.search_query.trim().is_empty() {
            for session_ref in &filtered_refs {
                if let Some(session) = self.session_by_ref(*session_ref)
                    && self.session_recently_closed(session)
                {
                    saved_ids.insert(session.id.clone());
                    self.push_visible_session(*session_ref);
                }
            }
        }

        let placement = saved_placement::SavedPlacement::load();
        let now = chrono::Utc::now();
        for session_ref in &filtered_refs {
            if let Some(session) = self.session_by_ref(*session_ref)
                && !saved_ids.contains(&session.id)
                && placement.boosted(session, now)
            {
                saved_ids.insert(session.id.clone());
                saved_sessions.push(*session_ref);
            }
        }

        saved_sessions.sort_by_cached_key(|session_ref| {
            std::cmp::Reverse(
                self.session_by_ref(*session_ref)
                    .map(super::session_resume_time)
                    .unwrap_or_default(),
            )
        });

        if !saved_sessions.is_empty() {
            self.items.push(PickerItem::SavedHeader {
                session_count: saved_sessions.len(),
            });
            self.item_to_session.push(None);

            for session_ref in saved_sessions {
                self.push_visible_session(session_ref);
            }
        }

        if !self.all_server_groups.is_empty() {
            // Partition the filtered refs by group in a single pass instead of
            // rescanning every filtered ref once per group. The previous code
            // was O(groups * filtered_refs); with many remote/server groups and
            // many sessions this scaled poorly on every search keystroke. One
            // bucketing pass is O(filtered_refs), then emitting is O(groups).
            let mut group_buckets: Vec<Vec<SessionRef>> =
                vec![Vec::new(); self.all_server_groups.len()];
            for session_ref in filtered_refs.iter().copied() {
                if let SessionRef::Group {
                    group_idx,
                    session_idx,
                } = session_ref
                    && let Some(group) = self.all_server_groups.get(group_idx)
                    && group
                        .sessions
                        .get(session_idx)
                        .is_some_and(|session| !saved_ids.contains(&session.id))
                {
                    group_buckets[group_idx].push(session_ref);
                }
            }

            let mut grouped_sections: Vec<(String, String, String, Vec<SessionRef>)> = Vec::new();
            for (group_idx, group) in self.all_server_groups.iter().enumerate() {
                // Cloud lease groups describe storage ownership, not a live
                // server. Keep them in the chronological history below.
                if group.icon == "☁" && !group.is_running {
                    continue;
                }
                let visible = std::mem::take(&mut group_buckets[group_idx]);
                if visible.is_empty() {
                    continue;
                }
                grouped_sections.push((
                    group.name.clone(),
                    group.icon.clone(),
                    group.version.clone(),
                    visible,
                ));
            }

            for (name, icon, version, visible) in grouped_sections {
                self.items.push(PickerItem::ServerHeader {
                    name,
                    icon,
                    version,
                    session_count: visible.len(),
                });
                self.item_to_session.push(None);

                for session_ref in visible {
                    self.push_visible_session(session_ref);
                }
            }

            let visible_orphans: Vec<SessionRef> = filtered_refs
                .iter()
                .copied()
                .filter(|session_ref| match session_ref {
                    SessionRef::Orphan(idx) => self
                        .all_orphan_sessions
                        .get(*idx)
                        .is_some_and(|session| !saved_ids.contains(&session.id)),
                    SessionRef::Group {
                        group_idx,
                        session_idx,
                    } => self
                        .all_server_groups
                        .get(*group_idx)
                        .filter(|group| group.icon == "☁" && !group.is_running)
                        .and_then(|group| group.sessions.get(*session_idx))
                        .is_some_and(|session| !saved_ids.contains(&session.id)),
                    _ => false,
                })
                .collect();
            if !visible_orphans.is_empty() {
                // Only separate history when an actual server section precedes
                // it. A cloud-only group must not introduce artificial chrome.
                if self
                    .items
                    .iter()
                    .any(|item| matches!(item, PickerItem::ServerHeader { .. }))
                {
                    self.items.push(PickerItem::OrphanHeader {
                        session_count: visible_orphans.len(),
                    });
                    self.item_to_session.push(None);
                }

                for session_ref in visible_orphans {
                    self.push_visible_session(session_ref);
                }
            }
        } else {
            let visible_sessions: Vec<SessionRef> = filtered_refs
                .iter()
                .copied()
                .filter(|session_ref| match session_ref {
                    SessionRef::Flat(idx) => self
                        .all_sessions
                        .get(*idx)
                        .is_some_and(|session| !saved_ids.contains(&session.id)),
                    _ => false,
                })
                .collect();
            for session_ref in visible_sessions {
                self.push_visible_session(session_ref);
            }
        }

        self.hidden_test_count =
            self.hidden_test_count_for_refs(&search_matches, show_test, filter_mode);

        let visible_ids = self.visible_session_ids();
        self.selected_session_ids
            .retain(|id| visible_ids.contains(id));

        let selected = current_selected_id
            .as_deref()
            .and_then(|id| self.find_item_index_for_session_id(id))
            .or_else(|| self.item_to_session.iter().position(|x| x.is_some()));
        self.list_state.select(selected);
        self.scroll_offset = 0;
        self.auto_scroll_preview = true;
    }

    pub(super) fn find_item_index_for_session_id(&self, session_id: &str) -> Option<usize> {
        self.item_to_session
            .iter()
            .enumerate()
            .find_map(|(item_idx, session_idx)| {
                session_idx
                    .and_then(|visible_idx| self.visible_sessions.get(visible_idx).copied())
                    .and_then(|session_ref| self.session_by_ref(session_ref))
                    .filter(|session| session.id == session_id)
                    .map(|_| item_idx)
            })
    }

    /// Toggle debug session visibility.
    pub(super) fn toggle_test_sessions(&mut self) {
        self.show_test_sessions = !self.show_test_sessions;
        self.rebuild_items();
    }

    /// Apply the current-project default only when the user opted in with
    /// `display.resume_project_scope`. Resume is intentionally global by
    /// default, so this is a no-op unless enabled.
    pub fn apply_resume_project_scope_default(&mut self) {
        if crate::config::config().display.resume_project_scope {
            self.prefer_current_dir_filter();
        }
    }

    /// Open `/resume` scoped to the current project when it has sessions, so
    /// a crashed terminal finds its own conversation first. `s` still cycles
    /// to every session, and a choice made by the user is never overridden.
    pub fn prefer_current_dir_filter(&mut self) {
        if self.filter_mode_user_chosen || self.filter_mode != SessionFilterMode::All {
            return;
        }
        let has_match = self.all_session_refs().into_iter().any(|session_ref| {
            self.session_by_ref(session_ref)
                .is_some_and(|session| !session.is_debug && self.session_in_current_dir(session))
        });
        if has_match {
            self.filter_mode = SessionFilterMode::CurrentDir;
            self.rebuild_items();
        }
    }

    pub(super) fn cycle_filter_mode(&mut self) {
        self.filter_mode_user_chosen = true;
        self.filter_mode = self.filter_mode.next();
        if self.filter_mode == SessionFilterMode::Active {
            self.refresh_live_presence();
        }
        self.rebuild_items();
    }

    pub(super) fn cycle_filter_mode_backwards(&mut self) {
        self.filter_mode_user_chosen = true;
        self.filter_mode = self.filter_mode.previous();
        if self.filter_mode == SessionFilterMode::Active {
            self.refresh_live_presence();
        }
        self.rebuild_items();
    }
}
