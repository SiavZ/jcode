// Purpose: Test search edits, unavailable models, preview activation and keyboard navigation.
// Invariants: Preserve selected route identity while filtering and never save an unavailable default.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: crossterm [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser/model_provider_scope.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// `/model` + Enter opens a browsable, searchable model picker instead of
// switching to the first listed model. `@provider` tokens and Ctrl+P scope
// the list to one provider. `/model <name>` still switches directly.

#[test]
fn clearing_model_search_preserves_selected_identity_and_route() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    type_into(&mut app, "opus");
    {
        let picker = app.inline_interactive_state.as_mut().unwrap();
        let index = picker.selected_entry_index().unwrap();
        picker.choose_route(index, 1);
        picker.column = picker.max_navigable_column();
    }
    press(&mut app, KeyCode::Esc);
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(picker.filter.is_empty());
    let selected = picker.selected_entry().unwrap();
    assert_eq!(selected.name, "claude-opus-4-8");
    assert_eq!(selected.active_option().unwrap().api_method, "openrouter");
    assert_eq!(picker.column, picker.max_navigable_column());
    assert!(app.pending_route_selection.is_none());
}

#[test]
fn backspace_clearing_model_search_preserves_selected_identity() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    type_into(&mut app, "v");
    assert_eq!(selected_row_name(&app), "deepseek-v4");
    press(&mut app, KeyCode::Backspace);
    assert_eq!(selected_row_name(&app), "deepseek-v4");
    assert!(
        app.inline_interactive_state
            .as_ref()
            .unwrap()
            .filter
            .is_empty()
    );
}

#[test]
fn backspace_broadening_model_search_preserves_selected_identity_and_route() {
    let mut app = create_test_app();
    let mut picker = model_browser_state(false);
    picker.entries = vec![
        model_browser_entry(
            "ux-alpha",
            &[("OpenAI-compatible", "openai-compatible:openai-compatible")],
        ),
        model_browser_entry(
            "ux-beta",
            &[
                ("OpenAI-compatible", "openai-compatible:openai-compatible"),
                ("OpenRouter", "openrouter"),
            ],
        ),
    ];
    picker.entries[0].is_current = true;
    picker.entries[0].usage_score = 100;
    picker.filtered = vec![0, 1];
    app.inline_interactive_state = Some(picker);
    type_into(&mut app, "ux-beta");
    {
        let picker = app.inline_interactive_state.as_mut().unwrap();
        let index = picker.selected_entry_index().unwrap();
        picker.choose_route(index, 1);
    }
    for _ in 0.."ux-beta".len() {
        press(&mut app, KeyCode::Backspace);
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let selected = picker.selected_entry().unwrap();
        assert_eq!(selected.name, "ux-beta", "filter={}", picker.filter);
        assert_eq!(selected.active_option().unwrap().api_method, "openrouter");
    }
    assert!(
        app.inline_interactive_state
            .as_ref()
            .unwrap()
            .filter
            .is_empty()
    );
}

#[test]
fn empty_model_search_preview_enter_preserves_query() {
    for direct_activation in [false, true] {
        let mut app = create_test_app();
        configure_available_model_browser_routes(&mut app);
        let input = "/model zzz-not-found";
        type_into(&mut app, input);
        assert!(
            app.inline_interactive_state
                .as_ref()
                .unwrap()
                .filtered
                .is_empty()
        );
        if direct_activation {
            assert!(app.activate_picker_from_preview());
        } else {
            press(&mut app, KeyCode::Enter);
        }
        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("empty model preview stays open");
        assert!(picker.preview);
        assert!(picker.filtered.is_empty());
        assert_eq!(picker.filter, "zzz-not-found");
        assert_eq!(app.input(), input);
        assert!(app.pending_route_selection.is_none());
    }
}

#[test]
fn unavailable_model_enter_keeps_search_and_explains_why() {
    let mut app = create_test_app();
    let mut picker = model_browser_state(false);
    picker.entries[0].options[0].available = false;
    picker.entries[0].options[0].detail = "Sign in to OpenAI".to_string();
    app.inline_interactive_state = Some(picker);
    type_into(&mut app, "gpt");
    press(&mut app, KeyCode::Enter);
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("unavailable stays open");
    assert_eq!(picker.filter, "gpt");
    assert_eq!(picker.selected_entry().unwrap().name, "gpt-5.5");
    assert!(picker.effort_step.is_none());
    let notice = app.status_notice().unwrap();
    assert!(notice.contains("unavailable"), "{notice}");
    assert!(notice.contains("Sign in to OpenAI"), "{notice}");
    assert!(app.pending_route_selection.is_none());
}

#[test]
fn unavailable_model_cannot_be_saved_as_default() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let mut picker = model_browser_state(false);
        picker.entries[0].options[0].available = false;
        app.inline_interactive_state = Some(picker);
        app.handle_key(KeyCode::Char('o'), KeyModifiers::CONTROL)
            .unwrap();
        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("unavailable stays open");
        assert!(picker.effort_step.is_none());
        assert!(
            crate::config::Config::load()
                .provider
                .default_model
                .is_none()
        );
        assert!(app.status_notice().unwrap().contains("unavailable"));
    });
}

#[test]
fn initial_model_selection_prefers_current_then_available_default_then_available() {
    let mut entries = model_browser_state(false).entries;
    entries[0].options[0].available = false;
    entries[0].is_default = true;
    assert_eq!(
        super::inline_interactive::model_picker_initial_selection(&entries),
        1
    );
    entries[2].is_default = true;
    assert_eq!(
        super::inline_interactive::model_picker_initial_selection(&entries),
        2
    );
    let mut preview = model_browser_state(true);
    preview.entries = entries.clone();
    preview.selected = 2;
    assert!(super::inline_interactive::picker_enter_should_focus_model_browser(&preview));
    entries[0].is_current = true;
    assert_eq!(
        super::inline_interactive::model_picker_initial_selection(&entries),
        0
    );
    for entry in &mut entries {
        entry.is_current = false;
        for option in &mut entry.options {
            option.available = false;
        }
    }
    assert_eq!(
        super::inline_interactive::model_picker_initial_selection(&entries),
        0
    );
}

/// These interaction tests need real, selectable routes. A names-only
/// catalog is intentionally conservative about availability and cannot prove
/// that Enter actually stages a switch.
fn configure_available_model_browser_routes(app: &mut App) {
    configure_test_remote_models(app);
    app.remote_provider_name = Some("OpenAI".to_string());
    app.remote_model_options = app
        .remote_available_entries
        .iter()
        .map(|model| crate::provider::ModelRoute {
            catalog_metadata: None,
            model: model.clone(),
            provider: "OpenAI".to_string(),
            api_method: "openai-oauth".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        })
        .collect();
}

fn model_browser_entry(name: &str, routes: &[(&str, &str)]) -> crate::tui::PickerEntry {
    crate::tui::PickerEntry {
        name: name.to_string(),
        options: routes
            .iter()
            .map(|(provider, api_method)| crate::tui::PickerOption {
                provider: provider.to_string(),
                api_method: api_method.to_string(),
                available: true,
                detail: String::new(),
                estimated_reference_cost_micros: None,
            })
            .collect(),
        action: crate::tui::PickerAction::Model,
        selected_option: 0,
        is_current: false,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: usize::MAX,
        usage_score: 0,
        old: false,
        created_date: None,
        effort: None,
    }
}

fn model_browser_state(preview: bool) -> crate::tui::InlineInteractiveState {
    let entries = vec![
        model_browser_entry("gpt-5.5", &[("OpenAI", "openai-oauth")]),
        model_browser_entry(
            "claude-opus-4-8",
            &[("Anthropic", "claude-oauth"), ("Fireworks", "openrouter")],
        ),
        model_browser_entry("gemini-3-pro", &[("Gemini", "code-assist-oauth")]),
        model_browser_entry("deepseek-v4", &[("DeepSeek", "openrouter")]),
    ];
    crate::tui::InlineInteractiveState {
        kind: crate::tui::PickerKind::Model,
        filtered: (0..entries.len()).collect(),
        entries,
        selected: 0,
        column: 0,
        filter: String::new(),
        preview,
        scoped_route_restore: Vec::new(),
        effort_step: None,
    }
}

fn visible_model_names(app: &App) -> Vec<String> {
    let picker = app.inline_interactive_state.as_ref().expect("picker open");
    picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.clone())
        .collect()
}

fn type_into(app: &mut App, text: &str) {
    for c in text.chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
}

#[test]
fn bare_model_enter_opens_focused_browser_instead_of_switching() {
    let mut app = create_test_app();
    configure_available_model_browser_routes(&mut app);
    let model_before = app.remote_provider_model.clone();

    type_into(&mut app, "/model");
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("bare /model + Enter must keep the picker open");
    assert!(!picker.preview, "picker should be focused for browsing");
    assert_eq!(picker.column, 0);
    assert!(picker.filter.is_empty());
    assert_eq!(app.input(), "");
    assert_eq!(app.remote_provider_model, model_before, "no model switch");
}

#[test]
fn focused_browser_typing_searches_and_enter_selects() {
    let mut app = create_test_app();
    configure_available_model_browser_routes(&mut app);

    type_into(&mut app, "/model");
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    type_into(&mut app, "g52c");

    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert_eq!(picker.filter, "g52c");
    assert!(
        visible_model_names(&app)
            .first()
            .is_some_and(|name| name.starts_with("gpt-5.2-codex")),
        "{:?}",
        visible_model_names(&app)
    );

    enter_and_confirm_level(&mut app);
    assert!(
        app.pending_route_selection.is_some(),
        "Enter stages an available route"
    );
    assert!(
        app.inline_interactive_state.is_none(),
        "Enter on a searched row selects it and closes the browser"
    );
}

#[test]
fn model_with_name_still_previews_and_enter_selects() {
    let mut app = create_test_app();
    configure_available_model_browser_routes(&mut app);

    type_into(&mut app, "/model g52c");
    enter_and_confirm_level(&mut app);

    assert!(
        app.pending_route_selection.is_some(),
        "Enter stages an available route"
    );
    assert!(app.inline_interactive_state.is_none());
    assert!(app.input().is_empty());
}

#[test]
fn preview_enter_after_arrow_navigation_selects_that_row() {
    let mut app = create_test_app();
    configure_available_model_browser_routes(&mut app);

    type_into(&mut app, "/model");
    app.handle_key(KeyCode::Down, KeyModifiers::empty())
        .unwrap();
    enter_and_confirm_level(&mut app);

    assert!(
        app.pending_route_selection.is_some(),
        "Enter stages an available route"
    );
    assert!(
        app.inline_interactive_state.is_none(),
        "an explicit row choice is still selected by Enter"
    );
}

#[test]
fn focused_browser_page_keys_scroll() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));

    app.handle_key(KeyCode::End, KeyModifiers::empty()).unwrap();
    assert_eq!(app.inline_interactive_state.as_ref().unwrap().selected, 3);
    app.handle_key(KeyCode::Home, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.inline_interactive_state.as_ref().unwrap().selected, 0);
    app.handle_key(KeyCode::PageDown, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.inline_interactive_state.as_ref().unwrap().selected, 3);
}

#[path = "model_browser/model_provider_scope.rs"]
mod model_provider_scope;
