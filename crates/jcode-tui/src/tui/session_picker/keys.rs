// Purpose: Dispatch standalone press and repeat events and overlay shortcuts to search, navigation and resume actions.
// Invariants: Handle explicit takeover confirmation before normal shortcuts. Never interpret a release as selection.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui-core/src/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;

impl SessionPicker {
    /// Standalone picker input follows the main TUI's press/repeat policy.
    /// Release events must not trigger navigation, editing, or selection.
    pub(super) fn handle_key_event(&mut self, key: event::KeyEvent) -> Result<OverlayAction> {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return Ok(OverlayAction::Continue);
        }
        let key = jcode_tui_core::korean_input::normalize_key_event(key);
        self.handle_overlay_key(key.code, key.modifiers)
    }

    fn begin_claude_takeover_confirmation(&mut self) -> bool {
        let Some(target) = self.selected_live_claude_target() else {
            return false;
        };
        self.pending_claude_takeover = Some(target);
        true
    }

    fn handle_claude_takeover_confirmation_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Option<OverlayAction> {
        self.pending_claude_takeover.as_ref()?;
        if code == KeyCode::Char('c') && modifiers.contains(KeyModifiers::CONTROL) {
            self.pending_claude_takeover = None;
            return Some(OverlayAction::Close);
        }
        Some(match code {
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                let target = self.pending_claude_takeover.take()?;
                OverlayAction::Selected(PickerResult::TakeOverClaude(target))
            }
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Char('q') => {
                self.pending_claude_takeover = None;
                OverlayAction::Continue
            }
            _ => OverlayAction::Continue,
        })
    }

    #[cfg(test)]
    pub(crate) fn claude_takeover_confirmation_active_for_test(&self) -> bool {
        self.pending_claude_takeover.is_some()
    }

    /// Handle a key event when used as an overlay inside the main TUI.
    /// Returns:
    /// - `Some(PickerResult::Selected(targets))` if user selected one or more sessions
    /// - `Some(PickerResult::RestoreCrashedGroup)` if user chose crash-group restore
    /// - `None` if the overlay should close (Esc/q/Ctrl+C)
    /// - The method returns `Ok(true)` to keep the overlay open (still navigating)
    pub fn handle_overlay_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<OverlayAction> {
        if code != KeyCode::Enter {
            self.pending_search_submission = None;
        } else if self.pending_search_submission.is_some() {
            return Ok(self
                .poll_search_submission()
                .unwrap_or(OverlayAction::Continue));
        }
        let at = std::time::Instant::now();
        let before = self.latency_selection_id();
        let result = self.handle_overlay_key_inner(code, modifiers);
        self.latency_input_complete(before, at);
        result
    }

    fn handle_overlay_key_inner(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<OverlayAction> {
        self.copy_notice = None;
        if let Some(action) = self.handle_claude_takeover_confirmation_key(code, modifiers) {
            return Ok(action);
        }
        // Alt+S / Alt+Shift+S cycle filters from any mode, including while
        // typing a search query where plain `s` must stay literal text.
        if modifiers.contains(KeyModifiers::ALT) {
            match code {
                KeyCode::Char('s') if !modifiers.contains(KeyModifiers::SHIFT) => {
                    self.cycle_filter_mode();
                    return Ok(OverlayAction::Continue);
                }
                KeyCode::Char('S') | KeyCode::Char('s') => {
                    self.cycle_filter_mode_backwards();
                    return Ok(OverlayAction::Continue);
                }
                _ => {}
            }
        }
        if self.loading_message.is_some() {
            if self.handle_loading_search_key(code, modifiers) {
                return Ok(OverlayAction::Continue);
            }
            match code {
                KeyCode::Esc | KeyCode::Char('q') => return Ok(OverlayAction::Close),
                KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(OverlayAction::Close);
                }
                KeyCode::Char('/') => self.search_active = true,
                KeyCode::Char('s') => self.cycle_filter_mode(),
                KeyCode::Char('S') => self.cycle_filter_mode_backwards(),
                KeyCode::Char('d') => self.toggle_test_sessions(),
                _ => {}
            }
            return Ok(OverlayAction::Continue);
        }

        if self.search_active {
            return self.handle_search_key(code, modifiers);
        }

        // The first-run choice is deliberately simpler than the full session
        // picker: Enter or Space submits, and every other key rotates between
        // its two actions. This makes the page work without requiring users to
        // discover a particular navigation key.
        let code = if self.onboarding_banner_active() && code == KeyCode::Char(' ') {
            KeyCode::Enter
        } else {
            code
        };
        if self.onboarding_banner_active() && code != KeyCode::Enter {
            if self.onboarding_review_recent_project_highlighted() {
                self.onboarding_action = Some(OnboardingAction::StartNewSession);
            } else {
                self.onboarding_action = Some(OnboardingAction::ReviewRecentProject);
            }
            return Ok(OverlayAction::Continue);
        }

        // Type-to-search: a printable, non-shortcut character starts a search.
        if self.start_search_from_list_key(code, modifiers) {
            return Ok(OverlayAction::Continue);
        }

        match code {
            KeyCode::Esc => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.rebuild_items();
                    return Ok(OverlayAction::Continue);
                }
                return Ok(OverlayAction::Close);
            }
            KeyCode::Char('q') => return Ok(OverlayAction::Close),
            KeyCode::Char('y') if modifiers.is_empty() => {
                self.copy_selected_session_with(crate::tui::app::helpers::copy_to_clipboard);
            }
            KeyCode::Char(' ') => {
                self.toggle_selected_session();
            }
            KeyCode::Enter => {
                if self.onboarding_start_new_highlighted() {
                    return Ok(OverlayAction::Selected(PickerResult::StartNewSession));
                }
                if self.onboarding_review_recent_project_highlighted() {
                    return Ok(OverlayAction::Selected(PickerResult::ReviewRecentProject));
                }
                if self.queue_search_submission(modifiers) {
                    return Ok(OverlayAction::Continue);
                }
                let targets = self.selection_or_current_targets();
                if !targets.is_empty() {
                    return Ok(OverlayAction::Selected(
                        self.selection_result_for_enter(targets, modifiers),
                    ));
                }
            }
            KeyCode::Char('R') | KeyCode::Char('B') | KeyCode::Char('b') => {
                if let Some(info) = &self.crashed_sessions {
                    return Ok(OverlayAction::Selected(PickerResult::RestoreCrashedGroup(
                        info.session_ids.clone(),
                    )));
                }
            }
            KeyCode::Char('/') => {
                self.search_active = true;
            }
            KeyCode::Char('d') => {
                self.toggle_test_sessions();
            }
            KeyCode::Char('a') => {
                self.show_spawned_sessions = !self.show_spawned_sessions;
                self.cached_search_query.clear();
                self.cached_search_refs.clear();
                self.rebuild_items();
            }
            KeyCode::Char('T') => {
                self.begin_claude_takeover_confirmation();
            }
            KeyCode::Char('s') => {
                self.cycle_filter_mode();
            }
            KeyCode::Char('S') => {
                self.cycle_filter_mode_backwards();
            }
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(OverlayAction::Close);
            }
            _ => {}
        }
        if self.handle_focus_navigation_key(code, modifiers) {
            return Ok(OverlayAction::Continue);
        }
        Ok(OverlayAction::Continue)
    }
}
