// Purpose: Filter login options, move focus and expand additional providers.
// Invariants: Enter first focuses an unselected preview and starts a login only for a selected provider.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn test_login_picker_preview_stays_open_and_updates_filter() {
    let mut app = create_test_app();

    for c in "/login za".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("login picker preview should be open");
    assert!(picker.preview);
    assert_eq!(picker.kind, crate::tui::PickerKind::Login);
    assert_eq!(picker.filter, "za");
    assert!(
        picker
            .filtered
            .iter()
            .any(|&i| picker.entries[i].name == "Z.AI")
    );
    assert_eq!(app.input(), "/login za");
}

#[test]
fn test_login_picker_preview_enter_starts_login_flow() {
    let mut app = create_test_app();

    for c in "/login zai".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    assert!(app.inline_interactive_state.is_none());
    match app.pending_login {
        Some(crate::tui::app::auth::PendingLogin::ApiKeyProfile {
            provider,
            openai_compatible_profile: Some(profile),
            ..
        }) => {
            assert_eq!(provider, "Z.AI");
            assert_eq!(profile.id, crate::provider_catalog::ZAI_PROFILE.id);
        }
        ref other => panic!("unexpected pending login state: {other:?}"),
    }
}

#[test]
fn test_typing_login_auto_inserts_filter_space() {
    let mut app = create_test_app();

    for c in "/login".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }

    // The trailing space arms provider filtering immediately, so the next
    // keystrokes filter the login picker instead of extending the command.
    assert_eq!(app.input(), "/login ");
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("login picker preview should be open");
    assert!(picker.preview);
    assert_eq!(picker.kind, crate::tui::PickerKind::Login);
    assert_eq!(picker.filter, "");

    // A habitual manually-typed space is swallowed instead of doubling up.
    app.handle_key(KeyCode::Char(' '), KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input(), "/login ");

    for c in "za".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    assert_eq!(app.input(), "/login za");
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("login picker preview should stay open");
    assert_eq!(picker.filter, "za");
}

#[test]
fn test_login_preview_enter_without_selection_focuses_picker_instead_of_logging_in() {
    let mut app = create_test_app();

    for c in "/login".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    // No filter and no explicit selection: Enter must not launch the first
    // provider's login flow. It focuses the picker for a deliberate choice.
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("login picker should stay open after bare Enter");
    assert!(!picker.preview, "picker should be focused (not preview)");
    assert_eq!(picker.kind, crate::tui::PickerKind::Login);
    assert!(app.pending_login.is_none());
    assert_eq!(app.input(), "");
}

#[test]
fn test_login_preview_enter_after_navigation_starts_selected_login() {
    let mut app = create_test_app();

    for c in "/login".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    // Navigate deliberately to the offline API-key flow by semantic action,
    // rather than assuming a fixed number of saved-account/add-account rows.
    let picker = app.inline_interactive_state.as_ref().unwrap();
    let target = picker
        .filtered
        .iter()
        .position(|&index| {
            matches!(
                &picker.entries[index].action,
                crate::tui::PickerAction::AutoApiKey
            )
        })
        .expect("Paste an API key login should be listed in starter view");
    for _ in 0..target {
        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    assert!(
        app.inline_interactive_state.is_none(),
        "picker should close after selecting a provider"
    );
    assert!(
        app.pending_login.is_some(),
        "selected provider login flow should start"
    );
}

#[test]
fn test_login_picker_starts_collapsed_with_more_providers_and_expands_on_enter() {
    let mut app = create_test_app();
    app.open_login_picker_inline();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("login picker should be open");
    assert_eq!(picker.kind, crate::tui::PickerKind::Login);
    // Starter view should stay compact (<= 7 rows, never pushed below the fold
    // by saved accounts or other configured providers) and end with
    // "More providers (N)…".
    assert!(
        picker.filtered.len() <= 7,
        "starter list should stay compact (<= 7 rows), got {}",
        picker.filtered.len()
    );
    assert!(
        picker.filtered.len() < picker.entries.len(),
        "starter list ({}) should be shorter than full catalog ({})",
        picker.filtered.len(),
        picker.entries.len()
    );
    let expand_pos = picker
        .filtered
        .iter()
        .position(|&index| {
            matches!(
                picker.entries[index].action,
                crate::tui::PickerAction::ExpandLoginProviders
            )
        })
        .expect("More providers expand row should be visible in starter view");
    assert!(
        picker.filtered.iter().any(|&i| matches!(
            picker.entries[i].action,
            crate::tui::PickerAction::AutoApiKey
        )),
        "Paste an API key should be in starter view"
    );
    let starter_names: Vec<&str> = picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.as_str())
        .collect();
    assert_eq!(
        &starter_names[..5],
        &[
            "OpenAI",
            "Anthropic/Claude",
            "Google (Antigravity)",
            "Paste an API key",
            "Auto Import",
        ],
        "starter view should list OpenAI, Anthropic/Claude, Google (Antigravity), Paste an API key, Auto Import first; got {:?}",
        starter_names
    );
    assert!(
        !starter_names.contains(&"GitHub Copilot"),
        "GitHub Copilot should be collapsed under More providers"
    );
    assert!(
        !picker
            .filtered
            .iter()
            .any(|&i| picker.entries[i].name == "Z.AI"),
        "non-starter unconfigured provider should be collapsed by default"
    );

    // Typing a filter immediately searches hidden providers without expanding.
    for ch in "z.ai".chars() {
        app.handle_key(KeyCode::Char(ch), KeyModifiers::empty())
            .unwrap();
    }
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(
        picker
            .filtered
            .iter()
            .any(|&i| picker.entries[i].name == "Z.AI"),
        "typing filter should immediately surface hidden providers like Z.AI"
    );
    assert!(
        !picker.filtered.iter().any(|&i| matches!(
            picker.entries[i].action,
            crate::tui::PickerAction::ExpandLoginProviders
        )),
        "More providers expand row should not clutter filtered search results"
    );
    for _ in 0.."z.ai".len() {
        app.handle_key(KeyCode::Backspace, KeyModifiers::empty())
            .unwrap();
    }

    // Clearing the filter returns to the collapsed starter list, and pressing
    // Enter on "More providers" expands in place without closing picker.
    for _ in 0..expand_pos {
        app.handle_key(KeyCode::Down, KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("expanding More providers should keep login picker open");
    assert_eq!(picker.filtered.len(), picker.entries.len());
    assert!(
        picker
            .filtered
            .iter()
            .any(|&i| picker.entries[i].name == "Z.AI"),
        "expanded login picker should reveal hidden providers like Z.AI"
    );
    assert!(
        !picker
            .entries
            .iter()
            .any(|e| matches!(e.action, crate::tui::PickerAction::ExpandLoginProviders)),
        "ExpandLoginProviders row should be removed once expanded"
    );
}
