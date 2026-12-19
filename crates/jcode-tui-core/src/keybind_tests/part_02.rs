// Purpose: Verify terminal Option escape encodings, function key parsing and directional workspace aliases.
// Invariants: Reject default effort escape aliases after remapping and accept multiple configured workspace chords.
// Outbound module/file tree:
// crates/jcode-tui-core/src/keybind_tests/part_02.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-core/src/keybind/navigation.rs
// └── external: crossterm [test]
#[test]
fn effort_switch_keys_match_macos_terminal_option_arrow_escape_encoding() {
    let keys = EffortSwitchKeys {
        increase: parse_keybinding("alt+right").expect("alt+right should parse"),
        decrease: parse_keybinding("alt+left").expect("alt+left should parse"),
    };

    // Terminal.app and many iTerm2 profiles encode Option+Right as ESC+f
    // and Option+Left as ESC+b. Crossterm reports those as Alt+F/B.
    assert_eq!(
        keys.macos_option_arrow_escape_direction_for(KeyCode::Char('f'), KeyModifiers::ALT),
        Some(1)
    );
    assert_eq!(
        keys.macos_option_arrow_escape_direction_for(KeyCode::Char('b'), KeyModifiers::ALT),
        Some(-1)
    );
    assert_eq!(
        keys.macos_option_arrow_escape_direction_for(KeyCode::Char('f'), KeyModifiers::empty()),
        None
    );
}

#[test]
fn effort_switch_keys_do_not_apply_macos_escape_aliases_after_remap() {
    let keys = EffortSwitchKeys {
        increase: parse_keybinding("ctrl+right").expect("ctrl+right should parse"),
        decrease: parse_keybinding("ctrl+left").expect("ctrl+left should parse"),
    };

    assert_eq!(
        keys.macos_option_arrow_escape_direction_for(KeyCode::Char('f'), KeyModifiers::ALT),
        None
    );
    assert_eq!(
        keys.macos_option_arrow_escape_direction_for(KeyCode::Char('b'), KeyModifiers::ALT),
        None
    );
}

#[test]
fn test_parse_function_keybinding_for_copilot_style_keys() {
    let binding = parse_keybinding("ctrl+shift+f23").expect("f23 binding should parse");
    assert_eq!(binding.code, KeyCode::F(23));
    assert!(binding.modifiers.contains(KeyModifiers::CONTROL));
    assert!(binding.modifiers.contains(KeyModifiers::SHIFT));
    assert_eq!(format_binding(&binding), "Ctrl+Shift+F23");
}

#[test]
fn workspace_navigation_keys_match_super_bindings() {
    let keys = WorkspaceNavigationKeys {
        left: vec![KeyBinding {
            code: KeyCode::Char('h'),
            modifiers: KeyModifiers::SUPER,
        }],
        down: vec![KeyBinding {
            code: KeyCode::Char('j'),
            modifiers: KeyModifiers::SUPER,
        }],
        up: vec![KeyBinding {
            code: KeyCode::Char('k'),
            modifiers: KeyModifiers::SUPER,
        }],
        right: vec![KeyBinding {
            code: KeyCode::Char('l'),
            modifiers: KeyModifiers::SUPER,
        }],
    };

    assert_eq!(
        keys.direction_for(KeyCode::Char('h'), KeyModifiers::SUPER),
        Some(WorkspaceNavigationDirection::Left)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('j'), KeyModifiers::SUPER),
        Some(WorkspaceNavigationDirection::Down)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('k'), KeyModifiers::SUPER),
        Some(WorkspaceNavigationDirection::Up)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('l'), KeyModifiers::SUPER),
        Some(WorkspaceNavigationDirection::Right)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('h'), KeyModifiers::ALT),
        None
    );
}

#[test]
fn workspace_navigation_keys_support_multiple_aliases() {
    let keys = WorkspaceNavigationKeys {
        left: vec![
            KeyBinding {
                code: KeyCode::Char('h'),
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Left,
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Left,
                modifiers: KeyModifiers::ALT,
            },
            KeyBinding {
                code: KeyCode::Char('h'),
                modifiers: KeyModifiers::CONTROL,
            },
        ],
        down: vec![
            KeyBinding {
                code: KeyCode::Char('j'),
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Down,
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Down,
                modifiers: KeyModifiers::ALT,
            },
            KeyBinding {
                code: KeyCode::Char('j'),
                modifiers: KeyModifiers::CONTROL,
            },
        ],
        up: vec![
            KeyBinding {
                code: KeyCode::Char('k'),
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Up,
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Up,
                modifiers: KeyModifiers::ALT,
            },
            KeyBinding {
                code: KeyCode::Char('k'),
                modifiers: KeyModifiers::CONTROL,
            },
        ],
        right: vec![
            KeyBinding {
                code: KeyCode::Char('l'),
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Right,
                modifiers: KeyModifiers::SUPER,
            },
            KeyBinding {
                code: KeyCode::Right,
                modifiers: KeyModifiers::ALT,
            },
            KeyBinding {
                code: KeyCode::Char('l'),
                modifiers: KeyModifiers::CONTROL,
            },
        ],
    };

    assert_eq!(
        keys.direction_for(KeyCode::Left, KeyModifiers::SUPER),
        Some(WorkspaceNavigationDirection::Left)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Right, KeyModifiers::ALT),
        Some(WorkspaceNavigationDirection::Right)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('j'), KeyModifiers::CONTROL),
        Some(WorkspaceNavigationDirection::Down)
    );
    assert_eq!(
        keys.direction_for(KeyCode::Char('k'), KeyModifiers::CONTROL),
        Some(WorkspaceNavigationDirection::Up)
    );
}
