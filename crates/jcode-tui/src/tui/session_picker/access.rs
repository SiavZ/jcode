// Purpose: Resolve visible rows, resume targets, project membership, onboarding actions and selection changes.
// Invariants: Use checked indices and shared Git directories. Start a latency measurement only when the selected identity changes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── external: ratatui [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/startup_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;

/// Normalize a working directory string for equality comparison: trim trailing
/// slashes (except root) and surrounding whitespace so `/foo/bar` and
/// `/foo/bar/` match.
fn normalize_dir(dir: &str) -> String {
    let trimmed = dir.trim();
    let stripped = trimmed.trim_end_matches('/');
    if stripped.is_empty() {
        trimmed.to_string()
    } else {
        stripped.to_string()
    }
}

fn dir_is_home(dir: &str) -> bool {
    jcode_env::home_dir().is_some_and(|home| normalize_dir(&home.to_string_lossy()) == dir)
}

/// Shared `.git` directory of the repository containing `dir`, resolving
/// linked worktrees (`.git` file + `commondir`) to the main repository.
fn git_common_dir(dir: &Path) -> Option<PathBuf> {
    for ancestor in dir.ancestors() {
        let dot_git = ancestor.join(".git");
        if dot_git.is_dir() {
            return preview_result(dot_git.canonicalize(), "repository directory");
        }
        if dot_git.is_file() {
            let contents = preview_result(std::fs::read_to_string(&dot_git), "worktree link")?;
            let gitdir = ancestor.join(contents.trim().strip_prefix("gitdir:")?.trim());
            let common = match std::fs::read_to_string(gitdir.join("commondir")) {
                Ok(rel) => gitdir.join(rel.trim()),
                Err(_) => gitdir,
            };
            return preview_result(common.canonicalize(), "Git common directory");
        }
    }
    None
}

impl SessionPicker {
    /// Record the working directory `/resume` was opened from so sessions that
    /// share it can be visually highlighted in the list.
    pub fn set_current_dir(&mut self, dir: Option<String>) {
        self.current_dir = dir.map(|d| normalize_dir(&d));
        self.current_repo = self
            .current_dir
            .as_deref()
            .and_then(|dir| git_common_dir(Path::new(dir)));
        self.same_project_cache.borrow_mut().clear();
    }

    /// Whether the given session belongs to the project the picker was opened
    /// from: the same directory, a subdirectory of it, or another worktree of
    /// the same git repository.
    pub(in crate::tui) fn session_in_current_dir(&self, session: &SessionInfo) -> bool {
        let (Some(current), Some(dir)) =
            (self.current_dir.as_deref(), session.working_dir.as_deref())
        else {
            return false;
        };
        let dir = normalize_dir(dir);
        if dir == current {
            return true;
        }
        // Opening `/resume` from $HOME would otherwise claim every session.
        if !dir_is_home(current) && dir.starts_with(&format!("{current}/")) {
            return true;
        }
        let Some(repo) = self.current_repo.as_ref() else {
            return false;
        };
        if let Some(&hit) = self.same_project_cache.borrow().get(&dir) {
            return hit;
        }
        let hit = git_common_dir(Path::new(&dir)).is_some_and(|common| &common == repo);
        self.same_project_cache.borrow_mut().insert(dir, hit);
        hit
    }

    /// Record the session the picker was opened from so it can be labeled in
    /// the list (most useful in the Active view).
    pub fn set_current_session_id(&mut self, session_id: Option<String>) {
        self.current_session_id = session_id;
    }

    /// Whether this entry is the session the picker was opened from.
    pub(in crate::tui) fn session_is_current(&self, session: &SessionInfo) -> bool {
        self.current_session_id.as_deref() == Some(session.id.as_str())
    }

    /// Turn this picker into the first-run action-only experience. The suggested
    /// Git-based bug review starts highlighted above the blank-session action.
    pub fn activate_onboarding_banner(&mut self, banner_lines: Vec<Line<'static>>) {
        self.onboarding_banner = Some(banner_lines);
        self.onboarding_action = Some(OnboardingAction::ReviewRecentProject);
    }

    /// Whether the onboarding banner experience is active.
    pub fn onboarding_banner_active(&self) -> bool {
        self.onboarding_banner.is_some()
    }

    /// Whether the onboarding "Start a new session" row is currently highlighted.
    pub fn onboarding_start_new_highlighted(&self) -> bool {
        self.onboarding_banner.is_some()
            && self.onboarding_action == Some(OnboardingAction::StartNewSession)
    }

    /// Whether the onboarding recent-project review row is currently highlighted.
    pub fn onboarding_review_recent_project_highlighted(&self) -> bool {
        self.onboarding_banner.is_some()
            && self.onboarding_action == Some(OnboardingAction::ReviewRecentProject)
    }

    /// Number of sessions currently visible under the active filter.
    pub fn visible_session_count(&self) -> usize {
        self.visible_sessions
            .iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
            .count()
    }

    /// Resume target for the most recently active visible session, used by the
    /// onboarding flow to auto-select the latest transcript on timeout.
    pub fn latest_visible_resume_target(&self) -> Option<ResumeTarget> {
        self.visible_sessions
            .iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
            .max_by_key(|session| session_resume_time(session))
            .map(|session| session.resume_target.clone())
    }

    pub fn selected_session(&self) -> Option<&SessionInfo> {
        self.list_state.selected().and_then(|i| {
            self.item_to_session
                .get(i)
                .and_then(|opt| opt.as_ref())
                .and_then(|session_idx| self.visible_sessions.get(*session_idx))
                .copied()
                .and_then(|session_ref| self.session_by_ref(session_ref))
        })
    }

    /// Copy the highlighted session's resume identifier and report clipboard errors.
    pub(super) fn copy_selected_session_with(&mut self, copy: impl FnOnce(&str) -> bool) {
        let Some(session) = self.selected_session() else {
            self.copy_notice = Some("No session selected");
            return;
        };
        let is_path = matches!(session.resume_target, ResumeTarget::PiSession { .. });
        let copied = copy(session.resume_target.stable_id());
        self.copy_notice = Some(match (copied, is_path) {
            (true, true) => "Session path copied",
            (true, false) => "Session ID copied",
            (false, _) => "Could not copy to clipboard",
        });
    }

    pub fn session_for_target(&self, target: &ResumeTarget) -> Option<&SessionInfo> {
        self.visible_sessions
            .iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
            .find(|session| &session.resume_target == target)
    }

    pub(super) fn selection_or_current_targets(&self) -> Vec<ResumeTarget> {
        if !self.selected_session_ids.is_empty() {
            return self
                .visible_sessions
                .iter()
                .filter_map(|session_ref| self.session_by_ref(*session_ref))
                .filter(|session| self.selected_session_ids.contains(&session.id))
                .map(|session| session.resume_target.clone())
                .collect();
        }

        self.selected_session()
            .map_or_else(Vec::new, |session| vec![session.resume_target.clone()])
    }

    pub(super) fn selection_count(&self) -> usize {
        self.selected_session_ids.len()
    }

    pub fn clear_selected_sessions(&mut self) {
        self.selected_session_ids.clear();
    }

    pub(super) fn selected_session_ref(&self) -> Option<SessionRef> {
        self.list_state.selected().and_then(|i| {
            self.item_to_session
                .get(i)
                .and_then(|opt| opt.as_ref())
                .and_then(|idx| self.visible_sessions.get(*idx))
                .copied()
        })
    }

    pub(super) fn session_by_ref(&self, session_ref: SessionRef) -> Option<&SessionInfo> {
        match session_ref {
            SessionRef::Flat(idx) => self.all_sessions.get(idx),
            SessionRef::Group {
                group_idx,
                session_idx,
            } => self
                .all_server_groups
                .get(group_idx)
                .and_then(|group| group.sessions.get(session_idx)),
            SessionRef::Orphan(idx) => self.all_orphan_sessions.get(idx),
        }
    }

    pub(super) fn session_by_ref_mut(
        &mut self,
        session_ref: SessionRef,
    ) -> Option<&mut SessionInfo> {
        self.preview_fingerprints
            .get_mut()
            .retain(|(key, _)| *key != session_ref);
        match session_ref {
            SessionRef::Flat(idx) => self.all_sessions.get_mut(idx),
            SessionRef::Group {
                group_idx,
                session_idx,
            } => self
                .all_server_groups
                .get_mut(group_idx)
                .and_then(|group| group.sessions.get_mut(session_idx)),
            SessionRef::Orphan(idx) => self.all_orphan_sessions.get_mut(idx),
        }
    }

    pub(super) fn session_ref_for_id(&self, session_id: &str) -> Option<SessionRef> {
        if !self.all_server_groups.is_empty() {
            for (group_idx, group) in self.all_server_groups.iter().enumerate() {
                if let Some(session_idx) = group.sessions.iter().position(|s| s.id == session_id) {
                    return Some(SessionRef::Group {
                        group_idx,
                        session_idx,
                    });
                }
            }
            if let Some(idx) = self
                .all_orphan_sessions
                .iter()
                .position(|s| s.id == session_id)
            {
                return Some(SessionRef::Orphan(idx));
            }
        } else if let Some(idx) = self.all_sessions.iter().position(|s| s.id == session_id) {
            return Some(SessionRef::Flat(idx));
        }

        None
    }

    pub(super) fn push_visible_session(&mut self, session_ref: SessionRef) {
        let session_idx = self.visible_sessions.len();
        self.visible_sessions.push(session_ref);
        self.items.push(PickerItem::Session);
        self.item_to_session.push(Some(session_idx));
    }

    /// Iterate the sessions currently visible in the list (post filter/search).
    pub(in crate::tui) fn visible_session_iter(&self) -> impl Iterator<Item = &SessionInfo> + '_ {
        self.visible_sessions
            .iter()
            .filter_map(|session_ref| self.session_by_ref(*session_ref))
    }

    /// Test-only accessor: the source classification of every currently visible
    /// session. Used by onboarding tests to assert the combined external-CLI
    /// picker surfaces both Codex and Claude Code transcripts.
    #[cfg(test)]
    pub(crate) fn visible_session_iter_for_test(&self) -> impl Iterator<Item = &SessionInfo> + '_ {
        self.visible_session_iter()
    }
}

impl SessionPicker {
    pub fn debug_resume_latency(&self) -> serde_json::Value {
        self.resume_latency.json()
    }
    pub(super) fn latency_selection_id(&self) -> Option<String> {
        self.selected_session().map(|s| s.id.clone())
    }
    pub(super) fn latency_input_complete(
        &mut self,
        before: Option<String>,
        at: std::time::Instant,
    ) {
        let after = self.latency_selection_id();
        if before != after {
            if let Some(id) = after {
                self.resume_latency.begin(id, at);
            } else {
                self.resume_latency.abandon();
            }
        }
    }
}
