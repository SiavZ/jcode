// Purpose: Handle navigation and favorite or default shortcuts while the draft owns focus.
// Invariants: Pass ordinary typing through and transfer focus only for a consumed picker action.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
use super::*;

impl App {
    /// When a runtime model-picker preview is visible, route its favorite/default
    /// hotkeys to the focused picker handler. Returns true if the key was consumed.
    pub(in crate::tui::app) fn model_picker_preview_hotkey(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<bool> {
        let active = self
            .inline_interactive_state
            .as_ref()
            .map(|picker| picker.preview && picker_is_runtime_model_picker(picker))
            .unwrap_or(false);
        if !active {
            return Ok(false);
        }
        // Use Ctrl+O (set default) and Ctrl+N (toggle favorite) so the picker
        // preview no longer steals Ctrl+B / Ctrl+F / Alt+F, which are the tmux
        // prefix and readline word-navigation keys users rely on while editing
        // the `/model` command line. Cycling favorites stays on Shift+Tab.
        let is_default =
            modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 'o');
        let is_favorite =
            modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 'n');
        if is_default || is_favorite {
            self.handle_inline_interactive_key(code, modifiers)?;
            return Ok(true);
        }
        // Ctrl+P filters by provider. The preview's filter is owned by the
        // typed `/model …` text, so move into the focused browser first and
        // carry the typed search over.
        if modifiers.contains(KeyModifiers::CONTROL) && key_char_eq_ignore_ascii_case(code, 'p') {
            if let Some(ref mut picker) = self.inline_interactive_state {
                picker.preview = false;
                picker.column = 0;
            }
            self.input.clear();
            self.cursor_pos = 0;
            self.handle_inline_interactive_key(code, modifiers)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(in crate::tui::app) fn handle_inline_interactive_preview_key(
        &mut self,
        code: &KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<bool> {
        let is_preview = self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|p| p.preview);
        if !is_preview {
            return Ok(false);
        }
        if self.handle_account_default_shortcut(*code, modifiers) {
            return Ok(true);
        }
        match code {
            KeyCode::Down => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    let max = picker.filtered.len().saturating_sub(1);
                    picker.selected = (picker.selected + 1).min(max);
                }
                Ok(true)
            }
            KeyCode::Up => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    picker.selected = picker.selected.saturating_sub(1);
                }
                Ok(true)
            }
            KeyCode::Char('j') if modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    let max = picker.filtered.len().saturating_sub(1);
                    picker.selected = (picker.selected + 1).min(max);
                }
                Ok(true)
            }
            KeyCode::Char('k') if modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    picker.selected = picker.selected.saturating_sub(1);
                }
                Ok(true)
            }
            KeyCode::PageDown => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    let max = picker.filtered.len().saturating_sub(1);
                    picker.selected = (picker.selected + 5).min(max);
                }
                Ok(true)
            }
            KeyCode::PageUp => {
                if let Some(picker) = self.inline_interactive_state.as_mut() {
                    picker.selected = picker.selected.saturating_sub(5);
                }
                Ok(true)
            }
            KeyCode::Enter => {
                self.note_picker_command();
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.filtered.is_empty() {
                        if picker.is_loading_model_picker() {
                            // Focus the picker so the catalog can replace it in place.
                            picker.preview = false;
                            self.input.clear();
                            self.cursor_pos = 0;
                            return Ok(true);
                        }
                        if matches!(picker.kind, PickerKind::Account | PickerKind::Model) {
                            return Ok(true);
                        }
                        self.inline_interactive_state = None;
                        self.input.clear();
                        self.cursor_pos = 0;
                        return Ok(true);
                    }
                    // `/login` + immediate Enter should not silently launch the
                    // first provider's login flow. Without a filter or an
                    // explicit selection there is no clear user choice yet, so
                    // activate the picker and let them pick deliberately.
                    if picker.kind == PickerKind::Login
                        && picker.filter.is_empty()
                        && picker.selected == 0
                    {
                        picker.preview = false;
                        picker.column = 0;
                        self.input.clear();
                        self.cursor_pos = 0;
                        return Ok(true);
                    }
                    // Bare `/model` + Enter (or only `@provider` scopes) is a
                    // request to browse, not to pick whatever row is first.
                    if picker_enter_should_focus_model_browser(picker) {
                        picker.preview = false;
                        picker.column = 0;
                        self.input.clear();
                        self.cursor_pos = 0;
                        return Ok(true);
                    }
                    picker.preview = false;
                    if picker.kind == PickerKind::Usage {
                        picker.column = 0;
                        self.input.clear();
                        self.cursor_pos = 0;
                        self.request_usage_report();
                        return Ok(true);
                    }
                    picker.column = picker.preview_activation_column();
                }
                self.input.clear();
                self.cursor_pos = 0;
                self.handle_inline_interactive_key(KeyCode::Enter, modifiers)?;
                Ok(true)
            }
            KeyCode::Esc => {
                self.inline_interactive_state = None;
                self.input.clear();
                self.cursor_pos = 0;
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}
