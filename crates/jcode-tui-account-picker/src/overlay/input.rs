// Purpose: Translate key and pointer events into picker navigation, prompt actions and commands.
// Invariants: Require an unmodified y on the same pending row for removal or replacement. Disarm confirmation on navigation or clicks.
// Outbound module/file tree:
// crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt.rs
// ├── crates/jcode-tui-account-picker/src/overlay_render.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-account-picker/src/overlay/input.rs
// ├── crates/jcode-tui-account-picker/src/overlay.rs
// ├── crates/jcode-tui-account-picker/src/overlay_navigation_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_prompt_tests.rs
// ├── crates/jcode-tui-account-picker/src/overlay_tests.rs
// └── crates/jcode-tui-account-picker/src/overlay_tests/presentation.rs
use super::*;
use anyhow::Result;

impl AccountPicker {
    fn select_prev_provider_group(&mut self) {
        let Some(current_idx) = self.filtered.get(self.selected).copied() else {
            return;
        };
        let current_provider = self.items[current_idx].provider_id.as_str();
        let mut target = None;

        for pos in (0..self.selected).rev() {
            let provider_id = self.items[self.filtered[pos]].provider_id.as_str();
            if provider_id != current_provider {
                target = Some(pos);
                break;
            }
        }

        let Some(mut pos) = target else {
            return;
        };
        let provider_id = self.items[self.filtered[pos]].provider_id.clone();
        while pos > 0 && self.items[self.filtered[pos - 1]].provider_id == provider_id {
            pos -= 1;
        }
        self.selected = pos;
    }

    fn select_next_provider_group(&mut self) {
        let Some(current_idx) = self.filtered.get(self.selected).copied() else {
            return;
        };
        let current_provider = self.items[current_idx].provider_id.as_str();

        for pos in (self.selected + 1)..self.filtered.len() {
            let provider_id = self.items[self.filtered[pos]].provider_id.as_str();
            if provider_id != current_provider {
                self.selected = pos;
                break;
            }
        }
    }

    pub fn handle_overlay_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> Result<OverlayAction> {
        if self.prompt.is_some() {
            return Ok(self.handle_prompt_key(code, modifiers));
        }
        if let Some(target) = self.removal_confirmation {
            if code == KeyCode::Char('y')
                && modifiers.is_empty()
                && self.filtered.get(self.selected) == Some(&target)
            {
                self.removal_confirmation = None;
                return Ok(OverlayAction::Execute(self.items[target].command.clone()));
            }
            if code == KeyCode::Enter {
                return Ok(OverlayAction::Continue);
            }
            self.removal_confirmation = None;
            if code == KeyCode::Esc {
                return Ok(OverlayAction::Continue);
            }
        }
        match code {
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.apply_filter();
                    return Ok(OverlayAction::Continue);
                }
                if self.return_to_account_list() {
                    return Ok(OverlayAction::Continue);
                }
                return Ok(OverlayAction::Close);
            }
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(OverlayAction::Close);
            }
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
            }
            KeyCode::Down => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
            }
            KeyCode::Left => {
                self.select_prev_provider_group();
            }
            KeyCode::Right => {
                self.select_next_provider_group();
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(6);
            }
            KeyCode::PageDown => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 6).min(max);
            }
            KeyCode::Home => {
                self.selected = 0;
            }
            KeyCode::End => {
                self.selected = self.filtered.len().saturating_sub(1);
            }
            KeyCode::Backspace => {
                if self.filter.pop().is_some() {
                    self.apply_filter();
                }
            }
            KeyCode::Enter => {
                if self.open_selected_menu() {
                    return Ok(OverlayAction::Continue);
                }
                if let Some(item) = self.selected_item() {
                    if action_section(item) == ActionSection::Remove
                        || matches!(item.command, AccountPickerCommand::Replace { .. })
                    {
                        self.removal_confirmation = self.filtered.get(self.selected).copied();
                        return Ok(OverlayAction::Continue);
                    }
                    return Ok(OverlayAction::Execute(item.command.clone()));
                }
                return Ok(OverlayAction::Continue);
            }
            // Keep plain letters available for account search.
            KeyCode::Char('d')
                if modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT) =>
            {
                if let Some(AccountPickerCommand::Switch { provider, label }) =
                    self.selected_item().map(|item| &item.command)
                {
                    return Ok(OverlayAction::Execute(AccountPickerCommand::SetDefault {
                        provider: provider.clone(),
                        label: label.clone(),
                    }));
                }
            }
            KeyCode::Char(c)
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT) =>
            {
                self.filter.push(c);
                self.apply_filter();
            }
            _ => {}
        }
        Ok(OverlayAction::Continue)
    }

    pub fn handle_overlay_mouse(&mut self, mouse: MouseEvent) {
        // Any-motion tracking (?1003h) reports every pointer move; only a real
        // click or scroll may dismiss the removal confirmation.
        if matches!(
            mouse.kind,
            MouseEventKind::Moved | MouseEventKind::Up(_) | MouseEventKind::Drag(_)
        ) {
            return;
        }
        self.removal_confirmation = None;
        if self.prompt.is_some() {
            return;
        }
        let Some(list_inner) = self.last_action_list_area else {
            return;
        };
        let inside_list = mouse.column >= list_inner.x
            && mouse.column < list_inner.x.saturating_add(list_inner.width)
            && mouse.row >= list_inner.y
            && mouse.row < list_inner.y.saturating_add(list_inner.height);

        match mouse.kind {
            MouseEventKind::ScrollUp if inside_list => {
                self.selected = self.selected.saturating_sub(1);
            }
            MouseEventKind::ScrollDown if inside_list => {
                let max = self.filtered.len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
            }
            MouseEventKind::Down(MouseButton::Left) if inside_list => {
                let row = mouse.row.saturating_sub(list_inner.y);
                if let Some(visible_idx) = self.visible_index_for_action_row(row, list_inner.height)
                {
                    self.selected = visible_idx;
                }
            }
            _ => {}
        }
    }
}
