// Purpose: replace active completion spans and cycle suggestions with undo preservation.
// Invariants: Completion preserves draft suffixes and never dispatches commands.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/slash_command_parser.rs
// └── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/completion_autocomplete.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/control_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input_dropped_files.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/plugin_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/slash_command_boundaries.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
use super::*;
impl App {
    pub fn autocomplete(&mut self) -> bool {
        if let Some(range) = super::super::slash_command_parser::active_token_before_cursor(
            &self.input,
            self.cursor_pos,
        ) {
            return self
                .autocomplete_active_slash_token(range, self.get_suggestions_for(&self.input));
        }
        let current_suggestions = self.get_suggestions_for(&self.input);
        if let Some((ref base, idx)) = self.tab_completion_state.clone() {
            let base_suggestions = self.get_suggestions_for(base);
            if base_suggestions.len() > 1
                && base_suggestions.iter().any(|(cmd, _)| cmd == &self.input)
            {
                let next_index = (idx + 1) % base_suggestions.len();
                let (cmd, _) = &base_suggestions[next_index];
                self.remember_input_undo_state();
                self.input = cmd.clone();
                self.cursor_pos = self.input.len();
                self.tab_completion_state = Some((base.clone(), next_index));
                return true;
            }
        }
        if current_suggestions.is_empty() {
            self.tab_completion_state = None;
            return false;
        }
        if current_suggestions.len() == 1 && current_suggestions[0].0 == self.input {
            if !self.input.ends_with(' ') && Self::command_accepts_args(&self.input) {
                self.remember_input_undo_state();
                self.input.push(' ');
                self.cursor_pos = self.input.len();
                return true;
            }
            self.tab_completion_state = None;
            return false;
        }
        let selected = self
            .command_suggestion_selected
            .min(current_suggestions.len().saturating_sub(1));
        let (cmd, _) = &current_suggestions[selected];
        let base = self.input.clone();
        self.remember_input_undo_state();
        self.input = cmd.clone();
        if current_suggestions.len() == 1 && Self::command_accepts_args(&self.input) {
            self.input.push(' ');
        }
        self.cursor_pos = self.input.len();
        self.tab_completion_state = Some((base, selected));
        self.command_suggestion_selected = 0;
        true
    }
    fn autocomplete_active_slash_token(
        &mut self,
        range: (usize, usize),
        current_suggestions: Vec<(String, &'static str)>,
    ) -> bool {
        let current_token = self.input[range.0..range.1].to_string();
        if let Some((ref base, idx)) = self.tab_completion_state.clone()
            && super::super::slash_command_parser::active_token_before_cursor(base, base.len())
                .is_some()
        {
            let base_suggestions = self.get_suggestions_for(base);
            if base_suggestions.len() > 1
                && base_suggestions
                    .iter()
                    .any(|(command, _)| command == &current_token)
            {
                let next_index = (idx + 1) % base_suggestions.len();
                let (command, _) = &base_suggestions[next_index];
                self.remember_input_undo_state();
                self.input.replace_range(range.0..range.1, command.as_str());
                self.cursor_pos = range.0 + command.len();
                self.tab_completion_state = Some((base.clone(), next_index));
                return true;
            }
        }
        if current_suggestions.is_empty() {
            self.tab_completion_state = None;
            return false;
        }
        if current_suggestions.len() == 1 && current_suggestions[0].0 == current_token {
            if Self::command_accepts_args(&current_token) {
                self.remember_input_undo_state();
                self.input
                    .replace_range(range.0..range.1, &format!("{} ", current_token));
                self.cursor_pos = range.1 + 1;
                return true;
            }
            self.tab_completion_state = None;
            return false;
        }
        let selected = self
            .command_suggestion_selected
            .min(current_suggestions.len().saturating_sub(1));
        let (command, _) = &current_suggestions[selected];
        let base = self.input.clone();
        let mut replacement = command.clone();
        if current_suggestions.len() == 1 && Self::command_accepts_args(command) {
            replacement.push(' ');
        }
        self.remember_input_undo_state();
        self.input
            .replace_range(range.0..range.1, replacement.as_str());
        self.cursor_pos = range.0 + replacement.len();
        self.tab_completion_state = Some((base, selected));
        self.command_suggestion_selected = 0;
        true
    }
    pub fn reset_tab_completion(&mut self) {
        self.tab_completion_state = None;
        self.command_suggestion_selected = 0;
    }
}
