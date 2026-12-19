// Purpose: Rank session prompts for Ctrl+R and preview the selected match in the composer.
// Invariants: Limit matches to fifty and preserve the original draft when search is cancelled or finds nothing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_order_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_saved_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// └── crates/jcode-tui/src/tui/app/tui_state.rs
use super::*;
use crossterm::event::{KeyCode, KeyModifiers};
/// Cap on search matches kept in the overlay state.
const MAX_SEARCH_MATCHES: usize = 50;
impl App {
    /// Open the Ctrl+R reverse history search overlay. No matches are shown
    /// until the user types a query; the current input-line draft is saved so
    /// Esc can restore it after the live preview overwrites the input.
    pub(in crate::tui::app) fn open_prompt_history_search(&mut self) {
        self.capture_visible_prompt_history();
        let original_draft = self.take_input_draft();
        self.prompt_history_search = Some(PromptHistorySearchState {
            original_draft,
            ..PromptHistorySearchState::default()
        });
    }

    fn refresh_prompt_history_search_matches(&mut self) {
        let history = self.merged_prompt_history();
        let Some(state) = self.prompt_history_search.as_mut() else {
            return;
        };
        let query = state.query.trim().to_string();
        // Readline-style: an empty query matches nothing (the overlay only
        // shows results once the user starts typing).
        let mut matches: Vec<String> = if query.is_empty() {
            Vec::new()
        } else {
            let mut scored: Vec<(i32, usize, String)> = history
                .into_iter()
                .enumerate()
                .filter_map(|(recency, prompt)| {
                    // Free-form matcher: the query may match anywhere in the
                    // prompt (the slash-command scorer requires an anchored
                    // start and misses mid-prompt words).
                    jcode_fuzzy::fuzzy_score(&query, &prompt).map(|score| (score, recency, prompt))
                })
                .collect();
            // Best fuzzy score first; ties broken by recency (newest first).
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
            scored.into_iter().map(|(_, _, prompt)| prompt).collect()
        };
        matches.truncate(MAX_SEARCH_MATCHES);
        state.selected = state.selected.min(matches.len().saturating_sub(1));
        state.matches = matches;
        self.apply_prompt_history_search_preview();
    }

    /// Live-preview the selected match in the input line (readline-style).
    /// Falls back to the saved draft when nothing matches.
    fn apply_prompt_history_search_preview(&mut self) {
        let Some(state) = self.prompt_history_search.as_ref() else {
            return;
        };
        match state.matches.get(state.selected) {
            Some(prompt) => {
                self.input = prompt.clone();
                self.cursor_pos = self.input.len();
            }
            None => {
                self.input = state.original_draft.0.clone();
                self.cursor_pos = state.original_draft.1;
            }
        }
    }

    /// Handle a key event while the history search overlay is open.
    /// Consumes every key until the overlay closes (Enter/Esc).
    pub(in crate::tui::app) fn handle_prompt_history_search_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) {
        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
        match code {
            KeyCode::Esc => {
                self.cancel_prompt_history_search();
            }
            KeyCode::Char('g') | KeyCode::Char('c') | KeyCode::Char('d') if ctrl => {
                self.cancel_prompt_history_search();
            }
            KeyCode::Enter => {
                let selected = self
                    .prompt_history_search
                    .as_ref()
                    .and_then(|state| state.matches.get(state.selected).cloned());
                if let Some(prompt) = selected {
                    self.prompt_history_search = None;
                    self.input = prompt;
                    self.cursor_pos = self.input.len();
                    self.reset_tab_completion();
                    self.sync_model_picker_preview_from_input();
                } else {
                    self.cancel_prompt_history_search();
                }
            }
            // Up (or Ctrl+R again, readline-style) steps to an older match.
            KeyCode::Up => self.step_prompt_history_search(1),
            KeyCode::Char('r') if ctrl => self.step_prompt_history_search(1),
            KeyCode::Down => self.step_prompt_history_search(-1),
            KeyCode::Backspace => {
                if let Some(state) = self.prompt_history_search.as_mut() {
                    state.query.pop();
                }
                self.refresh_prompt_history_search_matches();
            }
            _ => {
                if let Some(text) = super::super::input::text_input_for_key(code, modifiers) {
                    if let Some(state) = self.prompt_history_search.as_mut() {
                        state.query.push_str(&text);
                        state.selected = 0;
                    }
                    self.refresh_prompt_history_search_matches();
                }
            }
        }
    }

    fn step_prompt_history_search(&mut self, delta: i64) {
        let Some(state) = self.prompt_history_search.as_mut() else {
            return;
        };
        if state.matches.is_empty() {
            return;
        }
        let max = state.matches.len() as i64 - 1;
        state.selected = (state.selected as i64 + delta).clamp(0, max) as usize;
        self.apply_prompt_history_search_preview();
    }

    /// Render-friendly snapshot of the search overlay for the UI layer.
    pub(crate) fn prompt_history_search_view(&self) -> Option<crate::tui::PromptHistorySearchView> {
        let state = self.prompt_history_search.as_ref()?;
        Some(crate::tui::PromptHistorySearchView {
            query: state.query.clone(),
            matches: state
                .matches
                .iter()
                .map(|prompt| single_line_preview(prompt))
                .collect(),
            selected: state.selected,
        })
    }
}
