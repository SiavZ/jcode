// Purpose: Load model, navigation, scroll, effort, speed and launcher bindings and format their hints.
// Invariants: Respect explicit disablement and use the registered defaults when parsing invalid bindings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-config-types/src/keybindings.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/tests.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/registry.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/tests.rs
// ├── crates/jcode-tui/src/tui/app/image_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/navigation/diagram.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/workspace.rs
// ├── crates/jcode-tui/src/tui/app/shortcut_hints.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_maintenance.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_keybindings.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// ├── crates/jcode-tui/src/tui/keybind/tests.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help/keys.rs
// ├── crates/jcode-tui/src/tui/ui_pinned/draw.rs
// └── src/cli/startup.rs
use crate::config::config;
use crossterm::event::{KeyCode, KeyModifiers};

use jcode_config_types::keybindings::default_binding_or;
pub use jcode_tui_core::keybind::{
    CenteredToggleKeys, EffortSwitchKeys, KeyBinding, ModelSwitchKeys, OptionalBinding, ScrollKeys,
    SpeedSwitchKeys, WorkspaceNavigationDirection, WorkspaceNavigationKeys,
};
use jcode_tui_core::keybind::{
    format_binding, is_disabled, macos_option_char_to_ascii_key, parse_bindings_or_default,
    parse_keybinding, parse_keybinding_list, parse_optional, parse_or_default,
};

// Re-export the per-platform keybinding registry + provenance + validation API
// so the rest of the TUI can reach it via `crate::tui::keybind::*`.
#[allow(unused_imports)]
pub use jcode_config_types::keybindings::{
    KEYBINDING_DEFAULTS, KeybindingDefault, KeybindingIssue, KeybindingIssueKind,
    KeybindingPlatform, KeybindingProvenance, PlatformDefault, default_binding,
    keybinding_defaults_report, validate_keybinding_defaults,
};

/// Emit a one-time log warning for every keybinding default that is asymmetric
/// across platforms or relies on an unconfirmed auto-translation. This is the
/// "check layer": it nudges developers to confirm/fix per-platform defaults
/// without blocking startup.
pub fn log_keybinding_default_warnings() {
    let issues = validate_keybinding_defaults();
    if issues.is_empty() {
        return;
    }
    crate::logging::warn(&format!(
        "KEYBINDINGS: {} default(s) need review (platform asymmetry / unconfirmed auto-translation)",
        issues.len()
    ));
    for issue in issues {
        crate::logging::warn(&format!("KEYBINDINGS: {}", issue.message));
    }
}

pub fn load_model_switch_keys() -> ModelSwitchKeys {
    let cfg = config();

    let default_next = KeyBinding {
        code: KeyCode::Tab,
        modifiers: KeyModifiers::CONTROL,
    };
    let default_prev = KeyBinding {
        code: KeyCode::Tab,
        modifiers: KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    };

    let (next, _) = parse_or_default(&cfg.keybindings.model_switch_next, default_next, "Ctrl+Tab");
    let (prev, _) = parse_optional(
        &cfg.keybindings.model_switch_prev,
        default_prev,
        "Ctrl+Shift+Tab",
    );

    ModelSwitchKeys { next, prev }
}

/// Binding that accepts the post-error fallback offer (switch to the next best
/// model/auth-method and resend). Defaults to Ctrl+Y; set "" to disable.
pub fn load_fallback_switch_key() -> OptionalBinding {
    let cfg = config();
    let raw = cfg.keybindings.fallback_switch.trim();
    if raw.is_empty() || is_disabled(raw) {
        return OptionalBinding::default();
    }
    match parse_keybinding(raw) {
        Some(binding) => OptionalBinding {
            label: Some(format_binding(&binding)),
            binding: Some(binding),
        },
        None => OptionalBinding {
            label: Some("Ctrl+Y".to_string()),
            binding: Some(KeyBinding {
                code: KeyCode::Char('y'),
                modifiers: KeyModifiers::CONTROL,
            }),
        },
    }
}

/// Human-facing label for the fallback-switch key, for use in offer messages.
pub fn fallback_switch_key_label() -> String {
    load_fallback_switch_key()
        .label
        .unwrap_or_else(|| "Ctrl+Y".to_string())
}

pub fn load_workspace_navigation_keys() -> WorkspaceNavigationKeys {
    let cfg = config();

    let default_left = KeyBinding {
        code: KeyCode::Char('h'),
        modifiers: KeyModifiers::ALT,
    };
    let default_down = KeyBinding {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::ALT,
    };
    let default_up = KeyBinding {
        code: KeyCode::Char('k'),
        modifiers: KeyModifiers::ALT,
    };
    let default_right = KeyBinding {
        code: KeyCode::Char('l'),
        modifiers: KeyModifiers::ALT,
    };

    let (left, _) =
        parse_bindings_or_default(&cfg.keybindings.workspace_left, vec![default_left], "Alt+H");
    let (down, _) =
        parse_bindings_or_default(&cfg.keybindings.workspace_down, vec![default_down], "Alt+J");
    let (up, _) =
        parse_bindings_or_default(&cfg.keybindings.workspace_up, vec![default_up], "Alt+K");
    let (right, _) = parse_bindings_or_default(
        &cfg.keybindings.workspace_right,
        vec![default_right],
        "Alt+L",
    );

    WorkspaceNavigationKeys {
        left,
        down,
        up,
        right,
    }
}

pub fn load_scroll_keys() -> ScrollKeys {
    let cfg = config();

    // Default to Ctrl+Shift+K/J for incremental scroll; Ctrl+K/J (un-shifted)
    // move by prompt. Alt+U/D for page scroll.
    let default_up = KeyBinding {
        code: KeyCode::Char('k'),
        modifiers: KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    };
    let default_down = KeyBinding {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    };
    let default_page_up = KeyBinding {
        code: KeyCode::Char('u'),
        modifiers: KeyModifiers::ALT,
    };
    let default_page_down = KeyBinding {
        code: KeyCode::Char('d'),
        modifiers: KeyModifiers::ALT,
    };
    let default_prompt_up = KeyBinding {
        code: KeyCode::Char('k'),
        modifiers: KeyModifiers::CONTROL,
    };
    let default_prompt_down = KeyBinding {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::CONTROL,
    };
    let default_bookmark = KeyBinding {
        code: KeyCode::Char('g'),
        modifiers: KeyModifiers::CONTROL,
    };

    let (up, _) = parse_or_default(&cfg.keybindings.scroll_up, default_up, "Ctrl+Shift+K");
    let (down, _) = parse_or_default(&cfg.keybindings.scroll_down, default_down, "Ctrl+Shift+J");
    let default_up_fallback = KeyBinding {
        code: KeyCode::Char('k'),
        modifiers: KeyModifiers::SUPER,
    };
    let default_down_fallback = KeyBinding {
        code: KeyCode::Char('j'),
        modifiers: KeyModifiers::SUPER,
    };
    let (up_fallback, _) = parse_optional(
        &cfg.keybindings.scroll_up_fallback,
        default_up_fallback,
        "Cmd+K",
    );
    let (down_fallback, _) = parse_optional(
        &cfg.keybindings.scroll_down_fallback,
        default_down_fallback,
        "Cmd+J",
    );
    let (page_up, _) = parse_or_default(&cfg.keybindings.scroll_page_up, default_page_up, "Alt+U");
    let (page_down, _) = parse_or_default(
        &cfg.keybindings.scroll_page_down,
        default_page_down,
        "Alt+D",
    );
    let (prompt_up, _) = parse_or_default(
        &cfg.keybindings.scroll_prompt_up,
        default_prompt_up,
        "Ctrl+K",
    );
    let (prompt_down, _) = parse_or_default(
        &cfg.keybindings.scroll_prompt_down,
        default_prompt_down,
        "Ctrl+J",
    );
    let (bookmark, _) =
        parse_or_default(&cfg.keybindings.scroll_bookmark, default_bookmark, "Ctrl+G");
    // Unlike the other scroll keys, an empty value disables the action, and a
    // comma-separated list binds aliases. Only a value that parses to nothing
    // at all (typos) falls back to the default.
    let to_bottom = {
        let raw = cfg.keybindings.scroll_to_bottom.trim();
        if raw.is_empty() || is_disabled(raw) {
            Vec::new()
        } else {
            let default_to_bottom =
                parse_keybinding_list(&default_binding_or("scroll_to_bottom", "ctrl+end, alt+q"));
            parse_bindings_or_default(raw, default_to_bottom, "Ctrl+End").0
        }
    };

    ScrollKeys {
        up,
        down,
        up_fallback,
        down_fallback,
        page_up,
        page_down,
        prompt_up,
        prompt_down,
        bookmark,
        to_bottom,
    }
}

pub fn load_effort_switch_keys() -> EffortSwitchKeys {
    let cfg = config();

    // macOS defaults to Cmd+Left/Right so Option+Left/Right stays free for
    // word navigation; other platforms keep Alt+Left/Right.
    let (default_increase, default_decrease, increase_label, decrease_label) =
        if cfg!(target_os = "macos") {
            (
                KeyBinding {
                    code: KeyCode::Right,
                    modifiers: KeyModifiers::SUPER,
                },
                KeyBinding {
                    code: KeyCode::Left,
                    modifiers: KeyModifiers::SUPER,
                },
                "Cmd+Right",
                "Cmd+Left",
            )
        } else {
            (
                KeyBinding {
                    code: KeyCode::Right,
                    modifiers: KeyModifiers::ALT,
                },
                KeyBinding {
                    code: KeyCode::Left,
                    modifiers: KeyModifiers::ALT,
                },
                "Alt+Right",
                "Alt+Left",
            )
        };

    let (increase, _) = parse_or_default(
        &cfg.keybindings.effort_increase,
        default_increase,
        increase_label,
    );
    let (decrease, _) = parse_or_default(
        &cfg.keybindings.effort_decrease,
        default_decrease,
        decrease_label,
    );

    EffortSwitchKeys { increase, decrease }
}

pub fn load_speed_switch_keys() -> SpeedSwitchKeys {
    let cfg = config();
    let (increase, _) = parse_optional(
        &cfg.keybindings.speed_increase,
        KeyBinding {
            code: KeyCode::Up,
            modifiers: KeyModifiers::ALT,
        },
        "Alt+Up",
    );
    let (decrease, _) = parse_optional(
        &cfg.keybindings.speed_decrease,
        KeyBinding {
            code: KeyCode::Down,
            modifiers: KeyModifiers::ALT,
        },
        "Alt+Down",
    );
    SpeedSwitchKeys { increase, decrease }
}

/// User-facing label for the speed cycle keys, e.g. "Alt+Down / Alt+Up".
pub fn speed_switch_keys_label() -> Option<String> {
    let keys = load_speed_switch_keys();
    match (keys.decrease.as_ref(), keys.increase.as_ref()) {
        (Some(down), Some(up)) => {
            Some(format!("{} / {}", format_binding(down), format_binding(up)))
        }
        (Some(only), None) | (None, Some(only)) => Some(format_binding(only)),
        (None, None) => None,
    }
}

/// User-facing label for the effort cycle keys, e.g. "Cmd+Left / Cmd+Right".
pub fn effort_switch_keys_label() -> String {
    let keys = load_effort_switch_keys();
    format!(
        "{} / {}",
        format_binding(&keys.decrease),
        format_binding(&keys.increase)
    )
}

/// Display label for the "next model" switch chord, or `None` when the binding
/// is disabled. Used by the learned-keybinding hint registry.
pub(crate) fn model_switch_next_label() -> Option<String> {
    let cfg = config();
    let raw = cfg.keybindings.model_switch_next.trim();
    if raw.is_empty() || is_disabled(raw) {
        return None;
    }
    Some(format_binding(&load_model_switch_keys().next))
}

/// Display label for the effort-increase chord, or `None` when disabled.
pub(crate) fn effort_increase_label() -> Option<String> {
    let cfg = config();
    let raw = cfg.keybindings.effort_increase.trim();
    if raw.is_empty() || is_disabled(raw) {
        return None;
    }
    Some(format_binding(&load_effort_switch_keys().increase))
}

/// Display label for the alignment (centered-mode) toggle, or `None` when unbound.
pub(crate) fn centered_toggle_label() -> Option<String> {
    load_centered_toggle_key()
        .toggle
        .as_ref()
        .map(format_binding)
}

pub fn load_centered_toggle_key() -> CenteredToggleKeys {
    let cfg = config();

    let default_toggle = KeyBinding {
        code: KeyCode::Char('c'),
        modifiers: KeyModifiers::ALT,
    };

    let (toggle, _) = parse_optional(&cfg.keybindings.centered_toggle, default_toggle, "Alt+C");

    CenteredToggleKeys { toggle }
}

mod toggles;
pub use toggles::*;

pub fn load_dictation_key() -> OptionalBinding {
    let cfg = config();
    let raw = cfg.dictation.key.trim();
    if raw.is_empty() || is_disabled(raw) {
        return OptionalBinding::default();
    }
    match parse_keybinding(raw) {
        Some(binding) => OptionalBinding {
            label: Some(format_binding(&binding)),
            binding: Some(binding),
        },
        None => OptionalBinding::default(),
    }
}

/// Optional binding that spawns a fresh jcode session in a new terminal window.
/// Unbound by default; users opt in with e.g. `new_terminal = "alt+enter"`.
pub fn load_new_terminal_key() -> OptionalBinding {
    let cfg = config();
    let raw = cfg.keybindings.new_terminal.trim();
    if raw.is_empty() || is_disabled(raw) {
        return OptionalBinding::default();
    }
    match parse_keybinding(raw) {
        Some(binding) => OptionalBinding {
            label: Some(format_binding(&binding)),
            binding: Some(binding),
        },
        None => OptionalBinding::default(),
    }
}

/// Optional binding that starts/stops built-in voice input.
/// Default: Ctrl+Space. Set "" to disable.
pub fn load_voice_input_key() -> OptionalBinding {
    let cfg = config();
    let raw = cfg.keybindings.voice_input.trim();
    if raw.is_empty() || is_disabled(raw) {
        return OptionalBinding::default();
    }
    match parse_keybinding(raw) {
        Some(binding) => OptionalBinding {
            label: Some(format_binding(&binding)),
            binding: Some(binding),
        },
        None => OptionalBinding::default(),
    }
}

/// Optional binding that opens the `/resume` session picker.
/// Default: Cmd+B on macOS, Alt+R elsewhere. Set "" to disable.
pub fn load_open_resume_key() -> OptionalBinding {
    let cfg = config();
    let raw = cfg.keybindings.open_resume.trim();
    if raw.is_empty() || is_disabled(raw) {
        return OptionalBinding::default();
    }
    match parse_keybinding(raw) {
        Some(binding) => OptionalBinding {
            label: Some(format_binding(&binding)),
            binding: Some(binding),
        },
        None => OptionalBinding::default(),
    }
}

#[cfg(test)]
mod tests;
