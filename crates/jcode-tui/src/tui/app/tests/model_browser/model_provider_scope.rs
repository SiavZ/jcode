// Purpose: Check provider tokens, route columns and provider cycling in preview and focused modes.
// Invariants: Use direct provider identity and restore the previous route after removing a scope.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn at_provider_token_filters_rows_and_scopes_route() {
    let mut picker = model_browser_state(false);
    picker.filter = "@anthropic".to_string();
    App::apply_inline_interactive_filter(&mut picker);

    let names: Vec<&str> = picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.as_str())
        .collect();
    assert_eq!(names, vec!["claude-opus-4-8"]);
    let entry = &picker.entries[picker.filtered[0]];
    assert_eq!(entry.active_option().unwrap().provider, "Anthropic");

    // `@openrouter` groups every route reached through OpenRouter.
    picker.filter = "@openrouter".to_string();
    App::apply_inline_interactive_filter(&mut picker);
    let names: Vec<&str> = picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.as_str())
        .collect();
    assert_eq!(names, vec!["claude-opus-4-8", "deepseek-v4"]);

    // Provider scope plus search text.
    picker.filter = "@openrouter deep".to_string();
    App::apply_inline_interactive_filter(&mut picker);
    assert_eq!(picker.filtered.len(), 1);
    assert_eq!(picker.entries[picker.filtered[0]].name, "deepseek-v4");

    // Direct `name@provider` syntax is plain search text, not a scope.
    let (scopes, search) = split_model_picker_filter("claude-opus-4-8@Fireworks");
    assert!(scopes.is_empty());
    assert_eq!(search, "claude-opus-4-8@Fireworks");
}

/// Review #1567: `@fireworks` must not match an OpenRouter route that only
/// names Fireworks upstream. Selecting it would send the request through
/// OpenRouter, a different provider than the filter names.
#[test]
fn provider_scope_never_matches_an_openrouter_upstream_label() {
    let mut picker = model_browser_state(false);
    picker.filter = "@fireworks".to_string();
    App::apply_inline_interactive_filter(&mut picker);
    assert!(
        picker.filtered.is_empty(),
        "no route is reached through Fireworks itself: {:?}",
        picker
            .filtered
            .iter()
            .map(|&i| &picker.entries[i].name)
            .collect::<Vec<_>>()
    );

    // The OpenRouter route is still reachable under the provider it uses.
    picker.filter = "@openrouter".to_string();
    App::apply_inline_interactive_filter(&mut picker);
    let entry = &picker.entries[picker.filtered[0]];
    assert_eq!(entry.name, "claude-opus-4-8");
    assert_eq!(entry.active_option().unwrap().api_method, "openrouter");
}

/// Review #1567: a scope switches a row to that provider's route only while
/// the scope applies. Clearing it (Esc, Backspace, Ctrl+P back to all) must
/// give the row back the route it had, so a later unscoped selection goes
/// where it went before the filter.
#[test]
fn clearing_a_provider_scope_restores_the_previous_route() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    let claude = |app: &App| {
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let entry = picker
            .entries
            .iter()
            .find(|e| e.name == "claude-opus-4-8")
            .unwrap();
        entry.active_option().unwrap().api_method.clone()
    };
    assert_eq!(claude(&app), "claude-oauth");

    type_into(&mut app, "@openrouter");
    assert_eq!(claude(&app), "openrouter", "scope selects its route");

    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert!(
        app.inline_interactive_state
            .as_ref()
            .unwrap()
            .filter
            .is_empty()
    );
    assert_eq!(claude(&app), "claude-oauth", "Esc restores the route");

    // Backspacing the scope away restores it too.
    type_into(&mut app, "@openrouter");
    for _ in 0.."@openrouter".len() {
        app.handle_key(KeyCode::Backspace, KeyModifiers::empty())
            .unwrap();
    }
    assert_eq!(claude(&app), "claude-oauth", "Backspace restores the route");

    // So does cycling Ctrl+P back to all providers.
    for _ in 0..5 {
        app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
            .unwrap();
    }
    assert_eq!(
        model_picker_active_provider(app.inline_interactive_state.as_ref().unwrap()),
        None
    );
    assert_eq!(
        claude(&app),
        "claude-oauth",
        "Ctrl+P to all restores the route"
    );
}

/// Review #1567: under `@openrouter` the Claude row has only one route in
/// scope, so Up/Down in the route column cannot move. That must not count as
/// picking the OpenRouter route: clearing the scope still restores the
/// user's Anthropic route.
#[test]
fn blocked_route_navigation_keeps_the_saved_route() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    let claude = |app: &App| {
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let entry = picker
            .entries
            .iter()
            .find(|e| e.name == "claude-opus-4-8")
            .unwrap();
        entry.active_option().unwrap().api_method.clone()
    };
    type_into(&mut app, "@openrouter");
    {
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|&i| picker.entries[i].name == "claude-opus-4-8")
            .unwrap();
        picker.column = 1;
    }
    assert_eq!(claude(&app), "openrouter");
    for code in [KeyCode::Up, KeyCode::Down, KeyCode::Down, KeyCode::Up] {
        app.handle_key(code, KeyModifiers::empty()).unwrap();
        assert_eq!(claude(&app), "openrouter", "no other route in scope");
    }
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    assert_eq!(
        claude(&app),
        "claude-oauth",
        "a key press that moved nothing must not drop the saved route"
    );
}

/// Review #1567: with a scope active the route column only moves between
/// routes of that provider, so the header's `Provider:` stays true. A route
/// the user picks by hand while scoped is kept after the scope is cleared.
#[test]
fn route_column_stays_inside_the_provider_scope() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    type_into(&mut app, "@anthropic");
    {
        let picker = app.inline_interactive_state.as_mut().unwrap();
        assert_eq!(picker.entries[picker.filtered[0]].name, "claude-opus-4-8");
        picker.column = 1;
    }
    let route = |app: &App| {
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let entry = &picker.entries[picker.filtered[picker.selected]];
        entry.active_option().unwrap().api_method.clone()
    };
    assert_eq!(route(&app), "claude-oauth");
    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(route(&app), "claude-oauth", "Down cannot leave @anthropic");
    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    assert_eq!(route(&app), "claude-oauth");

    // Unscoped, the route column reaches every route, and a route picked by
    // hand under a later scope survives clearing that scope.
    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
    let picker = app.inline_interactive_state.as_mut().unwrap();
    picker.selected = picker
        .filtered
        .iter()
        .position(|&i| picker.entries[i].name == "claude-opus-4-8")
        .unwrap();
    picker.column = 1;
    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    assert_eq!(
        route(&app),
        "openrouter",
        "unscoped Down reaches OpenRouter"
    );
}

#[test]
fn ctrl_p_cycles_providers_then_back_to_all() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));

    let ctrl_p = |app: &mut App| {
        app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
            .unwrap();
        model_picker_active_provider(app.inline_interactive_state.as_ref().unwrap())
    };

    assert_eq!(ctrl_p(&mut app).as_deref(), Some("OpenAI"));
    assert_eq!(visible_model_names(&app), vec!["gpt-5.5"]);
    assert_eq!(ctrl_p(&mut app).as_deref(), Some("Anthropic"));
    assert_eq!(ctrl_p(&mut app).as_deref(), Some("OpenRouter"));
    assert_eq!(
        visible_model_names(&app),
        vec!["claude-opus-4-8", "deepseek-v4"]
    );
    assert_eq!(ctrl_p(&mut app).as_deref(), Some("Gemini"));
    assert_eq!(ctrl_p(&mut app), None, "wraps to all providers");
    assert_eq!(visible_model_names(&app).len(), 4);

    // Search text survives provider cycling.
    type_into(&mut app, "claude");
    assert_eq!(ctrl_p(&mut app).as_deref(), Some("OpenAI"));
    assert!(visible_model_names(&app).is_empty());
    assert_eq!(ctrl_p(&mut app).as_deref(), Some("Anthropic"));
    assert_eq!(visible_model_names(&app), vec!["claude-opus-4-8"]);
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert_eq!(split_model_picker_filter(&picker.filter).1, "claude");
}

#[test]
fn ctrl_p_from_preview_focuses_browser_with_provider_scope() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(true));
    app.input = "/model ".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
        .unwrap();

    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(!picker.preview, "Ctrl+P moves into the focused browser");
    assert_eq!(
        model_picker_active_provider(picker).as_deref(),
        Some("OpenAI")
    );
    assert_eq!(app.input(), "");
}

#[test]
fn provider_only_scope_enter_keeps_browser_open() {
    let mut app = create_test_app();
    let mut picker = model_browser_state(true);
    picker.filter = "@openrouter".to_string();
    App::apply_inline_interactive_filter(&mut picker);
    app.inline_interactive_state = Some(picker);
    app.input = "/model @openrouter".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("provider-only scope + Enter should browse, not switch");
    assert!(!picker.preview);
    assert_eq!(
        visible_model_names(&app),
        vec!["claude-opus-4-8", "deepseek-v4"]
    );
}

fn review_provider_scope_picker() -> crate::tui::InlineInteractiveState {
    let mut picker = model_browser_state(false);
    picker.entries = vec![
        model_browser_entry("native-openai", &[("OpenAI", "openai-oauth")]),
        model_browser_entry(
            "direct-fireworks",
            &[("Fireworks", "openai-compatible:my-fireworks")],
        ),
        model_browser_entry("native-azure", &[("Azure OpenAI", "openrouter")]),
        model_browser_entry("routed-fireworks", &[("Fireworks", "openrouter")]),
        model_browser_entry("routed-azure", &[("Azure", "openrouter")]),
    ];
    picker.filtered = (0..picker.entries.len()).collect();
    picker
}

#[test]
fn review_provider_scope_openai_excludes_compatible_profiles_and_azure() {
    let mut picker = review_provider_scope_picker();
    for (scope, name) in [
        ("@openai", "native-openai"),
        ("@my-fireworks", "direct-fireworks"),
        ("@fireworks", "direct-fireworks"),
    ] {
        picker.filter = scope.into();
        App::apply_inline_interactive_filter(&mut picker);
        let names: Vec<_> = picker
            .filtered
            .iter()
            .map(|&i| picker.entries[i].name.as_str())
            .collect();
        assert_eq!(names, vec![name], "{scope}");
        assert_eq!(
            model_picker_active_provider(&picker).as_deref(),
            Some(if scope == "@openai" {
                "OpenAI"
            } else {
                "Fireworks"
            })
        );
    }
}

#[test]
fn review_provider_scope_azure_uses_direct_identity_in_filter_and_cycle() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(review_provider_scope_picker());
    let picker = app.inline_interactive_state.as_mut().unwrap();
    picker.filter = "@azure".into();
    App::apply_inline_interactive_filter(picker);
    assert_eq!(picker.filtered.len(), 1);
    assert_eq!(picker.selected_entry().unwrap().name, "native-azure");
    assert_eq!(
        model_picker_active_provider(picker).as_deref(),
        Some("Azure OpenAI")
    );
    app.handle_key(KeyCode::Char('p'), KeyModifiers::CONTROL)
        .unwrap();
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert_eq!(
        model_picker_active_provider(picker).as_deref(),
        Some("OpenRouter")
    );
    assert_eq!(
        visible_review_provider_scope_names(picker),
        vec!["routed-fireworks", "routed-azure"]
    );
}

fn visible_review_provider_scope_names(picker: &crate::tui::InlineInteractiveState) -> Vec<&str> {
    picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.as_str())
        .collect()
}
