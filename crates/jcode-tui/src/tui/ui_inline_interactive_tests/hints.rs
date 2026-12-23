// Purpose: Check the shortcut hints for model, account and agent pickers.
// Invariants: Compare the exact hint text for each picker kind.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive_tests/hints.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive_tests.rs
use super::*;

#[test]
fn model_picker_shows_default_shortcut_hint() {
    let picker = sample_picker();

    assert!(picker.shows_default_shortcut_hint());
}

#[test]
fn model_picker_keybind_hint_mentions_default_and_favorites() {
    let picker = sample_picker();
    let hint = model_picker_top_hint(&picker).expect("active model picker should show hint");

    assert!(hint.contains("Ctrl+O set default"));
    assert!(hint.contains("Ctrl+N favorite"));
}

#[test]
fn swarm_agent_model_picker_permanently_links_to_swarm_prompt_command() {
    let mut picker = sample_picker();
    for entry in &mut picker.entries {
        entry.action = crate::tui::PickerAction::AgentModelChoice {
            target: crate::tui::AgentModelTarget::Swarm,
            clear_override: false,
        };
    }

    let hint = model_picker_top_hint(&picker).expect("swarm picker should show prompt hint");
    assert!(hint.contains("/swarm-prompt"));
    assert!(hint.contains("swarm routing"));
}

#[test]
fn account_picker_hint_separates_window_choice_from_default() {
    let mut picker = sample_account_picker(false);
    let hint = model_picker_top_hint(&picker).expect("account instructions");
    assert!(hint.contains("Enter use in this window"));
    assert!(hint.contains("Ctrl+D default for new windows"));
    assert!(hint.contains("type to search"));
    picker.entries[0].action =
        crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
            provider_id: "claude-code".to_string(),
            label: "work".to_string(),
        });
    let hint = model_picker_top_hint(&picker).expect("Claude Code instructions");
    assert!(hint.contains("default: config.toml"));
    assert!(!hint.contains("Ctrl+D"));
}

#[test]
fn account_picker_hint_describes_actions_without_offering_default_shortcut() {
    use crate::tui::{AccountPickerAction, PickerAction};
    let mut picker = sample_account_picker(false);
    for (action, expected) in [
        (
            AccountPickerAction::Add {
                provider_id: "claude".to_string(),
            },
            "Enter sign in to another account",
        ),
        (
            AccountPickerAction::Replace {
                provider_id: "claude".to_string(),
                label: "claude-otter".to_string(),
            },
            "Enter refresh this saved login",
        ),
        (
            AccountPickerAction::OpenCenter {
                provider_filter: None,
            },
            "Enter open account center",
        ),
    ] {
        picker.entries[0].action = PickerAction::Account(action);
        let hint = model_picker_top_hint(&picker).unwrap();
        assert!(hint.contains(expected), "{hint}");
        assert!(!hint.contains("Ctrl+D"), "{hint}");
    }
    picker.filtered.clear();
    let hint = model_picker_top_hint(&picker).unwrap();
    assert!(hint.contains("Esc clear filter"));
    assert!(!hint.contains("Enter"));
}

/// `/agents` must say which settings a choice changes and how to switch:
/// the hint follows the `[session]` / `[global]` tags on the rows.
#[test]
fn agents_pickers_name_their_scope_and_the_toggle() {
    let mut picker = sample_picker();
    for entry in &mut picker.entries {
        entry.action = crate::tui::PickerAction::AgentModelChoice {
            target: crate::tui::AgentModelTarget::Review,
            clear_override: false,
        };
        for option in &mut entry.options {
            option.detail = format!("[session] {}", option.detail);
        }
    }
    let hint = model_picker_top_hint(&picker).expect("session hint");
    assert!(hint.contains("THIS SESSION ONLY"), "{hint}");
    assert!(hint.contains("Ctrl+G global default"), "{hint}");

    for entry in &mut picker.entries {
        for option in &mut entry.options {
            option.detail = option.detail.replacen("[session]", "[global]", 1);
        }
    }
    let hint = model_picker_top_hint(&picker).expect("global hint");
    assert!(hint.contains("GLOBAL DEFAULT"), "{hint}");
    assert!(hint.contains("Ctrl+G this session"), "{hint}");

    // The role list carries the scope in its row names.
    let mut roles = sample_picker();
    for entry in &mut roles.entries {
        entry.name = "Swarm [global]".to_string();
        entry.action = crate::tui::PickerAction::AgentTarget(crate::tui::AgentModelTarget::Swarm);
    }
    let hint = model_picker_top_hint(&roles).expect("role list hint");
    assert!(hint.contains("GLOBAL DEFAULT"), "{hint}");

    // The plain /model picker keeps its own key hint.
    let hint = model_picker_top_hint(&sample_picker()).expect("model hint");
    assert!(hint.contains("Ctrl+O set default"), "{hint}");
}
