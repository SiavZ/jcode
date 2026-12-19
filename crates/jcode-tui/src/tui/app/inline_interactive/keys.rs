// Purpose: Navigate picker rows, scopes and actions and invoke the favorite hotkey.
// Invariants: Give the active effort step first refusal and route Enter through selection confirmation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_routes.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/confirm.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/effort_step.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/login_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn handle_inline_interactive_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<()> {
        if self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|picker| picker.effort_step.is_some())
        {
            self.handle_model_effort_step_key(code, modifiers);
            return Ok(());
        }
        if self.showing_agent_profiles()
            && modifiers.contains(KeyModifiers::CONTROL)
            && ['g', 'o', 'n']
                .into_iter()
                .any(|key| key_char_eq_ignore_ascii_case(code, key))
        {
            self.set_status_notice(
                "Instruction profiles are session-only; no global default or favorites",
            );
            return Ok(());
        }
        if self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|picker| picker.kind == PickerKind::Account)
            && (matches!(code, KeyCode::Char('[' | ']'))
                || (modifiers.contains(KeyModifiers::CONTROL)
                    && key_char_eq_ignore_ascii_case(code, 'r')))
        {
            self.edit_selected_account_priority(code)?;
            return Ok(());
        }
        // `/agents` pickers: Ctrl+G switches between editing this session and
        // the global default, then reopens the same view in the other scope.
        if modifiers.contains(KeyModifiers::CONTROL)
            && key_char_eq_ignore_ascii_case(code, 'g')
            && let Some(view) = self
                .inline_interactive_state
                .as_ref()
                .and_then(agent_models_picker_view)
        {
            self.agent_models_global_scope = !self.agent_models_global_scope;
            match view {
                AgentModelsPickerView::Targets => self.open_agents_picker(),
                AgentModelsPickerView::Models(target) => self.open_agent_model_picker(target),
            }
            self.set_status_notice(if self.agent_models_global_scope {
                "/agents: editing the global default (all sessions)"
            } else {
                "/agents: editing this session only"
            });
            return Ok(());
        }
        // Account picker: Ctrl+D on a saved account makes it the default for
        // new windows (Enter uses it in this window). Bare letters search.
        if self.handle_account_default_shortcut(code, modifiers) {
            return Ok(());
        }
        match code {
            KeyCode::Esc => {
                if let Some(ref mut picker) = self.inline_interactive_state
                    && !picker.filter.is_empty()
                {
                    let selected_entry = picker.selected_entry_index();
                    picker.filter.clear();
                    Self::apply_inline_interactive_filter(picker);
                    if let Some(selected_entry) = selected_entry
                        && let Some(position) = picker
                            .filtered
                            .iter()
                            .position(|&index| index == selected_entry)
                    {
                        picker.selected = position;
                    }
                    return Ok(());
                }
                self.inline_interactive_state = None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                let vim_nav = self
                    .inline_interactive_state
                    .as_ref()
                    .map(|picker| {
                        picker.uses_compact_navigation() && picker.kind != PickerKind::Account
                    })
                    .unwrap_or(false);
                if matches!(code, KeyCode::Char('k'))
                    && !modifiers.contains(KeyModifiers::CONTROL)
                    && !vim_nav
                {
                    if let Some(ref mut picker) = self.inline_interactive_state {
                        picker.filter.push('k');
                        Self::apply_inline_interactive_filter(picker);
                    }
                    return Ok(());
                }
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.column == 0 {
                        picker.selected = picker.selected.saturating_sub(1);
                    } else if let Some(&idx) = picker.filtered.get(picker.selected) {
                        let scopes = model_picker_scopes(picker);
                        let next = step_scoped_route(&picker.entries[idx], &scopes, false);
                        picker.choose_route(idx, next);
                    }
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let vim_nav = self
                    .inline_interactive_state
                    .as_ref()
                    .map(|picker| {
                        picker.uses_compact_navigation() && picker.kind != PickerKind::Account
                    })
                    .unwrap_or(false);
                if matches!(code, KeyCode::Char('j'))
                    && !modifiers.contains(KeyModifiers::CONTROL)
                    && !vim_nav
                {
                    if let Some(ref mut picker) = self.inline_interactive_state {
                        picker.filter.push('j');
                        Self::apply_inline_interactive_filter(picker);
                    }
                    return Ok(());
                }
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.column == 0 {
                        let max = picker.filtered.len().saturating_sub(1);
                        picker.selected = (picker.selected + 1).min(max);
                    } else if let Some(&idx) = picker.filtered.get(picker.selected) {
                        let scopes = model_picker_scopes(picker);
                        let next = step_scoped_route(&picker.entries[idx], &scopes, true);
                        picker.choose_route(idx, next);
                    }
                }
            }
            KeyCode::PageDown | KeyCode::PageUp | KeyCode::Home | KeyCode::End => {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    let max = picker.filtered.len().saturating_sub(1);
                    picker.column = 0;
                    picker.selected = match code {
                        KeyCode::PageDown => (picker.selected + 10).min(max),
                        KeyCode::PageUp => picker.selected.saturating_sub(10),
                        KeyCode::Home => 0,
                        _ => max,
                    };
                }
            }
            KeyCode::Right => {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.uses_compact_navigation() {
                        return Ok(());
                    }
                    if picker.column < picker.max_navigable_column()
                        && let Some(&idx) = picker.filtered.get(picker.selected)
                        && (picker.entries[idx].options.len() > 1 || picker.column > 0)
                    {
                        picker.column += 1;
                    }
                }
            }
            KeyCode::BackTab => {
                if self
                    .inline_interactive_state
                    .as_ref()
                    .map(picker_is_runtime_model_picker)
                    .unwrap_or(false)
                {
                    self.cycle_selected_model_favorite();
                    return Ok(());
                }
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.uses_compact_navigation() {
                        return Ok(());
                    }
                    if picker.column > 0 {
                        picker.column -= 1;
                    }
                }
            }
            KeyCode::Left => {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.uses_compact_navigation() {
                        return Ok(());
                    }
                    if picker.column > 0 {
                        picker.column -= 1;
                    }
                }
            }
            KeyCode::Tab => {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    if picker.uses_compact_navigation() {
                        return Ok(());
                    }
                    if picker.column == 0
                        && !picker.filter.is_empty()
                        && split_model_picker_filter(&picker.filter).0.is_empty()
                    {
                        Self::tab_complete_inline_interactive_filter(picker);
                    } else if picker.column < picker.max_navigable_column()
                        && let Some(&idx) = picker.filtered.get(picker.selected)
                        && (picker.entries[idx].options.len() > 1 || picker.column > 0)
                    {
                        picker.column += 1;
                    }
                }
            }
            code if modifiers.contains(KeyModifiers::CONTROL)
                && key_char_eq_ignore_ascii_case(code, 'p')
                && self
                    .inline_interactive_state
                    .as_ref()
                    .is_some_and(picker_is_runtime_model_picker) =>
            {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    let forward = !modifiers.contains(KeyModifiers::SHIFT)
                        && !matches!(code, KeyCode::Char('P'));
                    cycle_model_picker_provider(picker, forward);
                    picker.column = 0;
                }
            }
            code if modifiers.contains(KeyModifiers::CONTROL)
                && key_char_eq_ignore_ascii_case(code, 'o') =>
            {
                self.model_picker_save_default_key();
            }
            code if modifiers.contains(KeyModifiers::CONTROL)
                && key_char_eq_ignore_ascii_case(code, 'n') =>
            {
                self.toggle_selected_model_favorite();
            }
            KeyCode::Enter => return self.confirm_inline_picker_selection(),
            KeyCode::Backspace => {
                if let Some(ref mut picker) = self.inline_interactive_state {
                    let selected_entry = picker.selected_entry_index();
                    if picker.filter.pop().is_some() {
                        Self::apply_inline_interactive_filter(picker);
                        if let Some(selected_entry) = selected_entry
                            && let Some(position) = picker
                                .filtered
                                .iter()
                                .position(|&index| index == selected_entry)
                        {
                            picker.selected = position;
                        }
                    }
                }
            }
            KeyCode::Char(c) => {
                if let Some(ref mut picker) = self.inline_interactive_state
                    // Spaces separate independently matched search terms. The
                    // token matcher already permits those terms to appear in
                    // any order, so dropping whitespace here made that
                    // capability impossible to use from the picker.
                    && (!c.is_whitespace()
                        || (!picker.filter.is_empty() && !picker.filter.ends_with(' ')))
                {
                    picker.filter.push(if c.is_whitespace() { ' ' } else { c });
                    Self::apply_inline_interactive_filter(picker);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl App {
    pub(in crate::tui::app) fn cycle_model_favorite_hotkey(&mut self) {
        if self
            .inline_interactive_state
            .as_ref()
            .is_some_and(|picker| picker.effort_step.is_some())
        {
            return;
        }
        if self
            .inline_interactive_state
            .as_ref()
            .map(picker_is_runtime_model_picker)
            .unwrap_or(false)
        {
            self.cycle_selected_model_favorite();
            return;
        }

        self.open_model_picker_preserving_input();
        if !self
            .inline_interactive_state
            .as_ref()
            .map(picker_is_runtime_model_picker)
            .unwrap_or(false)
        {
            self.set_status_notice("Model favorites unavailable until model routes finish loading");
            return;
        }
        if self.cycle_model_favorite_after_current() {
            let _ = self.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE);
            // The hotkey switches at once: a favorite with a reasoning ladder
            // takes its preselected level (current, saved default, or high)
            // instead of stopping in the level step.
            if self
                .inline_interactive_state
                .as_ref()
                .is_some_and(|picker| picker.effort_step.is_some())
            {
                let _ = self.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE);
            }
        }
    }
}
