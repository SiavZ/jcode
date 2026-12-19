// Purpose: Exercise disabled and remapped toggles, modified Enter and macOS Option translations.
// Invariants: Check both platform branches and reject an unmodified letter as a panel toggle.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/keybind/tests.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn auto_poke_toggle_can_be_remapped_or_disabled() {
    let default = KeyBinding {
        code: KeyCode::Char('p'),
        modifiers: KeyModifiers::CONTROL,
    };
    let remapped = ToggleBinding::load_with_default("alt+p", default.clone());
    assert!(remapped.matches(KeyCode::Char('p'), KeyModifiers::ALT));
    assert!(!remapped.matches(KeyCode::Char('p'), KeyModifiers::CONTROL));

    let disabled = ToggleBinding::load_with_default("", default);
    assert!(disabled.binding().is_none());
    assert!(!disabled.matches(KeyCode::Char('p'), KeyModifiers::CONTROL));
}

#[test]
fn new_terminal_alt_enter_binding_parses_and_matches() {
    let binding = parse_keybinding("alt+enter").expect("alt+enter should parse");
    assert!(binding.matches(KeyCode::Enter, KeyModifiers::ALT));
    assert!(!binding.matches(KeyCode::Enter, KeyModifiers::empty()));
    assert!(!binding.matches(KeyCode::Enter, KeyModifiers::SHIFT));
    // format_binding renders the platform Alt label (Option symbol on
    // macOS, "Alt" elsewhere), so compare against alt_chord instead of a
    // hardcoded "Alt+Enter" that fails on macOS builds.
    assert_eq!(
        format_binding(&binding),
        jcode_tui_core::keybind::alt_chord("Enter")
    );
}

#[test]
fn side_panel_toggle_matches_alt_m_on_all_platforms() {
    assert!(matches_side_panel_toggle_key_for_platform(
        KeyCode::Char('m'),
        KeyModifiers::ALT,
        false,
    ));
    assert!(matches_side_panel_toggle_key_for_platform(
        KeyCode::Char('m'),
        KeyModifiers::ALT,
        true,
    ));
}

#[test]
fn side_panel_toggle_matches_macos_option_m_micro_sign() {
    assert!(matches_side_panel_toggle_key_for_platform(
        KeyCode::Char('µ'),
        KeyModifiers::empty(),
        true,
    ));
    assert!(!matches_side_panel_toggle_key_for_platform(
        KeyCode::Char('µ'),
        KeyModifiers::empty(),
        false,
    ));
}

#[test]
fn side_panel_toggle_rejects_plain_m() {
    assert!(!matches_side_panel_toggle_key_for_platform(
        KeyCode::Char('m'),
        KeyModifiers::empty(),
        true,
    ));
}

#[test]
fn macos_option_shortcut_chars_cover_builtin_alt_letter_shortcuts() {
    for (option_char, ascii) in [
        ('å', 'a'),
        ('∫', 'b'),
        ('ç', 'c'),
        ('∂', 'd'),
        ('´', 'e'),
        ('ƒ', 'f'),
        ('˙', 'h'),
        ('ˆ', 'i'),
        ('∆', 'j'),
        ('˚', 'k'),
        ('¬', 'l'),
        ('µ', 'm'),
        ('ß', 's'),
        ('†', 't'),
        ('¨', 'u'),
        ('√', 'v'),
        ('¥', 'y'),
    ] {
        assert_eq!(
            shortcut_char_for_macos_option_key_for_platform(
                KeyCode::Char(option_char),
                KeyModifiers::empty(),
                true,
            ),
            Some(ascii),
            "Option+{ascii} should map from {option_char}"
        );
    }
}

#[test]
fn macos_option_shift_shortcut_chars_cover_builtin_alt_shift_letter_shortcuts() {
    for (option_shift_char, ascii) in [
        ('Å', 'a'),
        ('ı', 'b'),
        ('Ç', 'c'),
        ('Î', 'd'),
        ('´', 'e'),
        ('Ï', 'f'),
        ('Ó', 'h'),
        ('ˆ', 'i'),
        ('Ô', 'j'),
        ('', 'k'),
        ('Ò', 'l'),
        ('Â', 'm'),
        ('Í', 's'),
        ('ˇ', 't'),
        ('¨', 'u'),
        ('◊', 'v'),
        ('Á', 'y'),
    ] {
        assert_eq!(
            shortcut_char_for_macos_option_shift_key_for_platform(
                KeyCode::Char(option_shift_char),
                KeyModifiers::empty(),
                true,
            ),
            Some(ascii),
            "Option+Shift+{ascii} should map from {option_shift_char}"
        );
    }
}
