// Purpose: Load panel and feature chords and translate macOS Option characters into shortcuts.
// Invariants: Honor disabled bindings and apply Unicode keyboard translations only on the matching platform.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/app/todos_view/panel.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/tests.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// └── crates/jcode-tui/src/tui/ui_overlays/help/keys.rs
use super::*;

/// A single configurable toggle binding plus, when the binding is `alt+<letter>`,
/// the letter used to match macOS terminals that insert Option+letter as a Unicode
/// character (e.g. Option+M -> `µ`).
#[derive(Clone, Debug)]
pub struct ToggleBinding {
    binding: Option<KeyBinding>,
    macos_option_letter: Option<char>,
}

impl ToggleBinding {
    fn load(raw: &str, default_letter: char) -> Self {
        Self::load_with_default(
            raw,
            KeyBinding {
                code: KeyCode::Char(default_letter),
                modifiers: KeyModifiers::ALT,
            },
        )
    }

    /// Load a toggle binding from an explicit default chord.
    pub(super) fn load_with_default(raw: &str, default: KeyBinding) -> Self {
        let default_label = format_binding(&default);
        let (binding, _) = parse_optional(raw, default, &default_label);
        let macos_option_letter = binding.as_ref().and_then(|b| {
            if b.modifiers == KeyModifiers::ALT
                && let KeyCode::Char(c) = b.code
            {
                return Some(c.to_ascii_lowercase());
            }
            None
        });
        Self {
            binding,
            macos_option_letter,
        }
    }

    pub fn matches(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        if let Some(binding) = &self.binding
            && binding.matches(code, modifiers)
        {
            return true;
        }
        // Legacy terminals report Alt+Shift+<letter> as an uppercase char with
        // only ALT set. Treat that as the explicit Shift chord.
        if let Some(binding) = &self.binding
            && binding.modifiers.contains(KeyModifiers::SHIFT)
            && !modifiers.contains(KeyModifiers::SHIFT)
            && let KeyCode::Char(c) = code
            && c.is_ascii_uppercase()
            && binding.matches(
                KeyCode::Char(c.to_ascii_lowercase()),
                modifiers | KeyModifiers::SHIFT,
            )
        {
            return true;
        }
        if let Some(letter) = self.macos_option_letter
            && shortcut_char_for_macos_option_key(code, modifiers) == Some(letter)
        {
            return true;
        }
        false
    }

    /// The configured chord, or `None` when the toggle is disabled.
    pub fn binding(&self) -> Option<&KeyBinding> {
        self.binding.as_ref()
    }
}

/// All configurable pane / mode toggle keybindings.
#[derive(Clone, Debug)]
pub struct ToggleKeys {
    pub auto_poke: ToggleBinding,
    pub side_panel: ToggleBinding,
    pub copy_selection: ToggleBinding,
    pub diagram_pane: ToggleBinding,
    pub diagram_pane_visibility: ToggleBinding,
    pub typing_scroll_lock: ToggleBinding,
    pub diff_mode_cycle: ToggleBinding,
    pub commit_log: ToggleBinding,
    pub info_widget: ToggleBinding,
    pub todo_card: ToggleBinding,
    pub swarm_panel_focus: ToggleBinding,
}

pub fn load_toggle_keys() -> ToggleKeys {
    let cfg = config();
    ToggleKeys {
        auto_poke: ToggleBinding::load_with_default(
            &cfg.keybindings.auto_poke_toggle,
            KeyBinding {
                code: KeyCode::Char('p'),
                modifiers: KeyModifiers::CONTROL,
            },
        ),
        side_panel: ToggleBinding::load(&cfg.keybindings.side_panel_toggle, 'm'),
        copy_selection: ToggleBinding::load(&cfg.keybindings.copy_selection_toggle, 'y'),
        diagram_pane: ToggleBinding::load(&cfg.keybindings.diagram_pane_toggle, 't'),
        diagram_pane_visibility: ToggleBinding::load_with_default(
            &cfg.keybindings.diagram_pane_visibility_toggle,
            KeyBinding {
                code: KeyCode::Char('m'),
                modifiers: KeyModifiers::ALT | KeyModifiers::SHIFT,
            },
        ),
        typing_scroll_lock: ToggleBinding::load(&cfg.keybindings.typing_scroll_lock_toggle, 's'),
        diff_mode_cycle: ToggleBinding::load(&cfg.keybindings.diff_mode_cycle, 'g'),
        commit_log: ToggleBinding::load(&cfg.keybindings.commit_log, 'g'),
        info_widget: ToggleBinding::load(&cfg.keybindings.info_widget_toggle, 'i'),
        todo_card: ToggleBinding::load(&cfg.keybindings.todo_card_toggle, 'x'),
        swarm_panel_focus: ToggleBinding::load_with_default(
            &cfg.keybindings.swarm_panel_focus,
            swarm_panel_focus_default(),
        ),
    }
}

/// The default swarm-panel focus chord: Alt+N.
fn swarm_panel_focus_default() -> KeyBinding {
    KeyBinding {
        code: KeyCode::Char('n'),
        modifiers: KeyModifiers::ALT,
    }
}

pub(crate) fn side_panel_toggle_key_label() -> String {
    jcode_tui_core::keybind::alt_chord("M")
}

pub(crate) fn diagram_pane_visibility_key_label() -> String {
    load_toggle_keys()
        .diagram_pane_visibility
        .binding()
        .map(format_binding)
        .unwrap_or_else(|| jcode_tui_core::keybind::alt_chord("Shift+M"))
}

/// Status-line hint shown when the full swarm page opens.
pub(crate) fn swarm_page_hint() -> String {
    use jcode_tui_core::keybind::alt_chord_lower;
    format!(
        "Swarm page: {} chat · {} select · {} open · esc",
        alt_chord_lower("n"),
        alt_chord_lower("↑/↓"),
        alt_chord_lower("o"),
    )
}

/// Human-friendly label for the configured todo-card toggle chord (e.g.
/// "Alt+X"), used in /todos help text.
pub(crate) fn todo_card_key_label() -> String {
    let cfg = config();
    let default = KeyBinding {
        code: KeyCode::Char('x'),
        modifiers: KeyModifiers::ALT,
    };
    let default_label = format_binding(&default);
    let (binding, _) = parse_optional(&cfg.keybindings.todo_card_toggle, default, &default_label);
    match binding {
        Some(b) => format_binding(&b),
        None => default_label,
    }
}

pub(crate) fn shortcut_char_for_macos_option_key(
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Option<char> {
    shortcut_char_for_macos_option_key_for_platform(code, modifiers, cfg!(target_os = "macos"))
}

pub(crate) fn shortcut_char_for_macos_option_shift_key(
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Option<char> {
    shortcut_char_for_macos_option_shift_key_for_platform(
        code,
        modifiers,
        cfg!(target_os = "macos"),
    )
}

pub(super) fn shortcut_char_for_macos_option_key_for_platform(
    code: KeyCode,
    modifiers: KeyModifiers,
    is_macos: bool,
) -> Option<char> {
    if !is_macos || !modifiers.is_empty() {
        return None;
    }
    macos_option_char_to_ascii_key(code)
}

pub(super) fn shortcut_char_for_macos_option_shift_key_for_platform(
    code: KeyCode,
    modifiers: KeyModifiers,
    is_macos: bool,
) -> Option<char> {
    if !is_macos || !modifiers.is_empty() {
        return None;
    }
    macos_option_shift_char_to_ascii_key(code)
}

fn macos_option_shift_char_to_ascii_key(code: KeyCode) -> Option<char> {
    let KeyCode::Char(ch) = code else {
        return None;
    };

    // macOS terminals that do not treat Option as Meta/Alt insert these Unicode
    // characters for Option+Shift+letter on a US keyboard. Copy badges advertise
    // [Alt] [⇧] [key], so normalize the inserted character back to the badge key.
    match ch {
        'Å' => Some('a'),
        'ı' => Some('b'),
        'Ç' => Some('c'),
        'Î' => Some('d'),
        '´' => Some('e'),
        'Ï' => Some('f'),
        '˝' => Some('g'),
        'Ó' => Some('h'),
        'ˆ' => Some('i'),
        'Ô' => Some('j'),
        '' => Some('k'),
        'Ò' => Some('l'),
        'Â' => Some('m'),
        '˜' => Some('n'),
        'Ø' => Some('o'),
        '∏' => Some('p'),
        'Œ' => Some('q'),
        '‰' => Some('r'),
        'Í' => Some('s'),
        'ˇ' => Some('t'),
        '¨' => Some('u'),
        '◊' => Some('v'),
        '„' => Some('w'),
        '˛' => Some('x'),
        'Á' => Some('y'),
        '¸' => Some('z'),
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn matches_side_panel_toggle_key_for_platform(
    code: KeyCode,
    modifiers: KeyModifiers,
    is_macos: bool,
) -> bool {
    if modifiers.contains(KeyModifiers::ALT) && matches!(code, KeyCode::Char('m')) {
        return true;
    }

    // macOS terminals often insert Option+M as `µ` unless Option is configured
    // as Meta/Alt. Treat that character as the same toggle so the advertised
    // shortcut works with the default Terminal/iTerm-style Option behavior.
    if shortcut_char_for_macos_option_key_for_platform(code, modifiers, is_macos) == Some('m') {
        return true;
    }

    false
}
