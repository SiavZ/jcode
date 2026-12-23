// Purpose: Build the shortcut hint shown at the top of the inline picker.
// Invariants: Hints name only shortcuts that work in the current picker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive/hints.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── crates/jcode-tui/src/tui/inline_picker/schema.rs
pub(super) fn model_picker_top_hint(
    picker: &crate::tui::InlineInteractiveState,
) -> Option<&'static str> {
    if picker.selected_entry().is_some_and(|entry| {
        matches!(
            entry.action,
            crate::tui::PickerAction::AgentProfiles
                | crate::tui::PickerAction::AgentProfileChoice(_)
        )
    }) {
        return Some(
            " INSTRUCTION PROFILE · THIS SESSION ONLY · Enter choose sources · Esc cancel · no global default",
        );
    }
    if picker.kind == crate::tui::PickerKind::Account {
        use crate::tui::{AccountPickerAction, PickerAction};
        return Some(match picker.selected_entry().map(|entry| &entry.action) {
            Some(PickerAction::Account(AccountPickerAction::Switch { provider_id, .. }))
                if provider_id == "claude-code" =>
            {
                " Enter use in this window · default: config.toml · type to search"
            }
            Some(PickerAction::Account(AccountPickerAction::Switch { .. })) => {
                " Enter use in this window · Ctrl+D default for new windows · type to search"
            }
            Some(PickerAction::Account(AccountPickerAction::Add { .. })) => {
                " Enter sign in to another account · type to search"
            }
            Some(PickerAction::Account(AccountPickerAction::Replace { .. })) => {
                " Enter refresh this saved login · type to search"
            }
            Some(PickerAction::Account(AccountPickerAction::OpenCenter { .. })) => {
                " Enter open account center · type to search"
            }
            Some(PickerAction::Account(AccountPickerAction::SetDefault { .. })) => {
                " Enter default for new/unpinned windows · type to search"
            }
            None => " Type to search · Esc clear filter",
            _ => " Enter open selected action · type to search",
        });
    }
    let is_swarm_agent_model_picker = picker.kind == crate::tui::PickerKind::Model
        && picker.entries.iter().any(|entry| {
            matches!(
                entry.action,
                crate::tui::PickerAction::AgentModelChoice {
                    target: crate::tui::AgentModelTarget::Swarm,
                    ..
                }
            )
        });
    if let Some(global) = agent_models_scope(picker) {
        return Some(match (global, is_swarm_agent_model_picker) {
            (true, false) => {
                " GLOBAL DEFAULT: changes every session without its own choice · Ctrl+G this session instead"
            }
            (false, false) => {
                " THIS SESSION ONLY: other sessions keep the global default · Ctrl+G global default"
            }
            (true, true) => {
                " GLOBAL DEFAULT (all sessions) · Ctrl+G this session · swarm routing: /swarm-prompt"
            }
            (false, true) => {
                " THIS SESSION ONLY · Ctrl+G global default · swarm routing: /swarm-prompt"
            }
        });
    }

    // The favorite/default hotkeys now work in both the focused picker and the
    // as-you-type preview, so the hint is shown whenever this is a runtime model
    // picker (i.e. it has selectable model rows).
    let is_runtime_model_picker = picker.kind == crate::tui::PickerKind::Model
        && picker
            .entries
            .iter()
            .any(|entry| matches!(entry.action, crate::tui::PickerAction::Model));
    if is_runtime_model_picker {
        Some(
            " keys: Ctrl+O set default · Ctrl+N favorite · Shift+Tab switch active model to next favorite",
        )
    } else {
        None
    }
}

/// Scope of an open `/agents` view: `Some(true)` edits the global default,
/// `Some(false)` this session, `None` when it is not an `/agents` view. Both
/// views tag every row with its scope (`Swarm [session]` role rows,
/// `[global] ...` model route details), so the scope is read from there.
fn agent_models_scope(picker: &crate::tui::InlineInteractiveState) -> Option<bool> {
    if picker.kind != crate::tui::PickerKind::Model || picker.effort_step.is_some() {
        return None;
    }
    let is_agents_view = picker.is_agent_target_picker()
        || picker.entries.iter().any(|entry| {
            matches!(
                entry.action,
                crate::tui::PickerAction::AgentModelChoice { .. }
            )
        });
    if !is_agents_view {
        return None;
    }
    Some(picker.entries.iter().any(|entry| {
        entry.name.ends_with("[global]")
            || entry
                .options
                .iter()
                .any(|option| option.detail.starts_with("[global]"))
    }))
}
