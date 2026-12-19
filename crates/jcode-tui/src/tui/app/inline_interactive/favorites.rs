// Purpose: Toggle persisted route favorites and advance the highlighted favorite.
// Invariants: Use stable route identity for cross-picker cycling and block local writes on SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/favorites.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
use super::*;

impl App {
    pub(super) fn toggle_selected_model_favorite(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(self, "Saving model favorites")
        {
            return;
        }
        let Some((entry_name, is_favorite, store)) = (|| {
            let picker = self.inline_interactive_state.as_mut()?;
            if !picker_is_runtime_model_picker(picker) || picker.filtered.is_empty() {
                return None;
            }
            let idx = picker.filtered[picker.selected];
            let entry = picker.entries.get_mut(idx)?;
            if !matches!(entry.action, PickerAction::Model) {
                return None;
            }
            let base_name = model_entry_base_name(entry);
            let route = entry.options.get(entry.selected_option).cloned()?;
            let key = model_picker_usage_key(&base_name, &route);
            let mut store = load_model_picker_favorites_store();
            store.version = MODEL_PICKER_FAVORITES_VERSION;
            let is_favorite = if store.favorites.remove(&key) {
                false
            } else {
                store.favorites.insert(key);
                true
            };
            entry.is_favorite = is_favorite;
            Some((entry.name.clone(), is_favorite, store))
        })() else {
            return;
        };
        save_model_picker_favorites_store(&store);
        self.invalidate_model_picker_cache();
        let action = if is_favorite {
            "Favorited"
        } else {
            "Unfavorited"
        };
        self.set_status_notice(format!("{} {}", action, entry_name));
    }

    pub(super) fn cycle_selected_model_favorite(&mut self) {
        let selected_name = (|| {
            let picker = self.inline_interactive_state.as_mut()?;
            if !picker_is_runtime_model_picker(picker) || picker.filtered.is_empty() {
                return None;
            }
            let total = picker.filtered.len();
            for offset in 1..=total {
                let next = (picker.selected + offset) % total;
                let entry_idx = picker.filtered[next];
                if picker
                    .entries
                    .get(entry_idx)
                    .map(|entry| entry.is_favorite)
                    .unwrap_or(false)
                {
                    picker.selected = next;
                    picker.column = 0;
                    return picker
                        .entries
                        .get(entry_idx)
                        .map(|entry| entry.name.clone());
                }
            }
            None
        })();
        if let Some(entry_name) = selected_name {
            self.set_status_notice(format!("Favorite → {}", entry_name));
        } else {
            self.set_status_notice("No favorited models yet. Use Ctrl+N to favorite one.");
        }
    }

    pub(super) fn cycle_model_favorite_after_current(&mut self) -> bool {
        let selected_name = (|| {
            let picker = self.inline_interactive_state.as_mut()?;
            if !picker_is_runtime_model_picker(picker) || picker.filtered.is_empty() {
                return None;
            }
            let next = next_model_favorite_after_current(picker)?;
            let entry_idx = picker.filtered[next];
            picker.selected = next;
            picker.column = 0;
            picker
                .entries
                .get(entry_idx)
                .map(|entry| entry.name.clone())
        })();
        if let Some(entry_name) = selected_name {
            self.set_status_notice(format!("Favorite → {}", entry_name));
            true
        } else {
            self.set_status_notice("No favorited models yet. Use Ctrl+N to favorite one.");
            false
        }
    }
}
