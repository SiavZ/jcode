// Purpose: Resolve flat and grouped session references against provider, project, visibility and search filters.
// Invariants: Keep held IDs in display order and use stable recency ties beneath identity and transcript ranks.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// └── crates/jcode-tui/src/tui/session_picker_presence.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
use super::*;

impl SessionPicker {
    fn normalized_search_query(query: &str) -> String {
        query.trim().to_lowercase()
    }

    pub(super) fn all_session_refs(&self) -> Vec<SessionRef> {
        let mut refs = Vec::new();
        if !self.all_server_groups.is_empty() {
            for (group_idx, group) in self.all_server_groups.iter().enumerate() {
                refs.extend(
                    (0..group.sessions.len()).map(|session_idx| SessionRef::Group {
                        group_idx,
                        session_idx,
                    }),
                );
            }
            refs.extend((0..self.all_orphan_sessions.len()).map(SessionRef::Orphan));
        } else {
            refs.extend((0..self.all_sessions.len()).map(SessionRef::Flat));
        }
        refs
    }

    pub(super) fn search_matched_session_refs(&mut self, query: &str) -> Vec<SessionRef> {
        let normalized = Self::normalized_search_query(query);
        if self.cached_search_query.is_empty() && !normalized.is_empty() {
            self.cached_search_refs.clear();
        }
        let mut transcript_search = std::mem::take(&mut self.transcript_search);
        transcript_search.reset(
            &normalized,
            self.all_sessions
                .iter()
                .chain(self.all_orphan_sessions.iter())
                .chain(
                    self.all_server_groups
                        .iter()
                        .flat_map(|group| group.sessions.iter()),
                ),
        );
        self.transcript_search = transcript_search;
        if normalized.is_empty() {
            self.cached_search_query.clear();
            self.cached_search_refs.clear();
            return self.all_session_refs();
        }

        // Only consume worker evidence here. Metadata and structured identity
        // matching run on the worker, regardless of history size.
        let candidates = self.all_session_refs();
        let matches = candidates
            .into_iter()
            .filter(|session_ref| {
                self.session_by_ref(*session_ref)
                    .is_some_and(|session| self.transcript_search.contains(&session.id))
            })
            .collect::<Vec<_>>();

        // Until the worker reports for this query, keep the rows already on
        // screen instead of blanking the list or showing a partial one.
        let hold = self.search_selection.holding()
            && self.transcript_search.pending()
            && !self.transcript_search.has_results()
            && (self.transcript_search.defers_metadata() || matches.is_empty());
        let matches = match self.search_selection.held.take() {
            Some(held) if hold => {
                let by_id: std::collections::HashMap<&str, SessionRef> = self
                    .all_session_refs()
                    .into_iter()
                    .filter_map(|session_ref| {
                        Some((self.session_by_ref(session_ref)?.id.as_str(), session_ref))
                    })
                    .collect();
                let refs = held
                    .iter()
                    .filter_map(|id| by_id.get(id.as_str()).copied())
                    .collect();
                self.search_selection.held = Some(held);
                refs
            }
            _ => matches,
        };

        self.cached_search_query = normalized;
        self.cached_search_refs = matches.clone();
        matches
    }

    pub(super) fn filtered_session_refs(
        &self,
        search_matches: &[SessionRef],
        show_test: bool,
        filter_mode: SessionFilterMode,
    ) -> Vec<SessionRef> {
        let mut filtered = search_matches
            .iter()
            .copied()
            .filter(|session_ref| {
                self.session_by_ref(*session_ref).is_some_and(|session| {
                    (show_test || !session.is_debug)
                        && (self.show_spawned_sessions || session.parent_id.is_none())
                        && self.session_matches_filter_mode(session, filter_mode)
                })
            })
            .collect::<Vec<_>>();
        if self.search_selection.holding() {
            // Held rows keep the order they were last displayed in.
            return filtered;
        }

        filtered.sort_by_cached_key(|session_ref| {
            std::cmp::Reverse(
                self.session_by_ref(*session_ref)
                    .map(super::session_resume_time)
                    .unwrap_or_default(),
            )
        });
        // Sort only numeric evidence computed by the worker. Stable sorting
        // keeps recency as the deterministic final tie-break.
        if !self.search_query.trim().is_empty() {
            filtered.sort_by_cached_key(|session_ref| {
                std::cmp::Reverse(self.session_by_ref(*session_ref).map(|session| {
                    let (complete, explicit, cloud) =
                        self.transcript_search.identity_rank(&session.id);
                    (
                        explicit,
                        cloud,
                        self.transcript_search.rank(&session.id),
                        complete,
                    )
                }))
            });
        }
        if filter_mode != SessionFilterMode::Active && self.search_query.trim().is_empty() {
            filtered.sort_by_key(|session_ref| {
                std::cmp::Reverse(self.session_by_ref(*session_ref).and_then(|session| {
                    self.session_recently_closed(session)
                        .then(|| self.recent_window_closures.get(&session.id).copied())
                        .flatten()
                }))
            });
        }
        if filter_mode == SessionFilterMode::Active && self.search_query.trim().is_empty() {
            // Triage order for the active sessions manager: sessions that are
            // ready for input (done streaming) float above ones still working,
            // each group keeping the recency order from the sort above.
            filtered.sort_by_key(|session_ref| {
                self.session_by_ref(*session_ref)
                    .map(|session| self.session_is_streaming(session))
                    .unwrap_or(false)
            });
        }
        filtered
    }

    pub(super) fn hidden_test_count_for_refs(
        &self,
        refs: &[SessionRef],
        show_test: bool,
        filter_mode: SessionFilterMode,
    ) -> usize {
        if show_test {
            return 0;
        }
        refs.iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
            .filter(|session| {
                session.is_debug && self.session_matches_filter_mode(session, filter_mode)
            })
            .count()
    }

    pub(super) fn visible_session_ids(&self) -> std::collections::HashSet<String> {
        self.visible_sessions
            .iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
            .map(|session| session.id.clone())
            .collect()
    }

    pub(in super::super) fn session_is_claude_code(session: &SessionInfo) -> bool {
        jcode_tui_session_picker::session_is_claude_code(session.source, &session.id)
    }

    pub(in super::super) fn session_is_codex(session: &SessionInfo) -> bool {
        jcode_tui_session_picker::session_is_codex(session.source, session.model.as_deref())
    }

    pub(in super::super) fn session_is_pi(session: &SessionInfo) -> bool {
        jcode_tui_session_picker::session_is_pi(
            session.source,
            session.provider_key.as_deref(),
            session.model.as_deref(),
        )
    }

    pub(in super::super) fn session_is_open_code(session: &SessionInfo) -> bool {
        jcode_tui_session_picker::session_is_open_code(
            session.source,
            session.provider_key.as_deref(),
        )
    }

    pub(in super::super) fn session_is_cursor(session: &SessionInfo) -> bool {
        jcode_tui_session_picker::session_is_cursor(session.source, session.provider_key.as_deref())
    }

    fn session_matches_filter_mode(
        &self,
        session: &SessionInfo,
        filter_mode: SessionFilterMode,
    ) -> bool {
        match filter_mode {
            SessionFilterMode::All => true,
            SessionFilterMode::CurrentDir => self.session_in_current_dir(session),
            SessionFilterMode::CatchUp => session.needs_catchup,
            SessionFilterMode::Saved => session.saved,
            SessionFilterMode::Cloud => session.server_icon.as_deref() == Some("☁"),
            SessionFilterMode::Active => self.session_is_live(session),
            SessionFilterMode::ClaudeCode => Self::session_is_claude_code(session),
            SessionFilterMode::Codex => Self::session_is_codex(session),
            SessionFilterMode::Pi => Self::session_is_pi(session),
            SessionFilterMode::OpenCode => Self::session_is_open_code(session),
            SessionFilterMode::Cursor => Self::session_is_cursor(session),
            SessionFilterMode::ExternalClis => {
                Self::session_is_codex(session)
                    || Self::session_is_claude_code(session)
                    || Self::session_is_pi(session)
                    || Self::session_is_open_code(session)
                    || Self::session_is_cursor(session)
            }
        }
    }
}
