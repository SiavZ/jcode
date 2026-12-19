// Purpose: Check legacy favorites, saved levels, pending loads and refreshed model catalogs.
// Invariants: Keep manual effort attached to its transport and prevent late loads from overriding confirmation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cache_signature.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

/// Favorites saved for an old "model (high)" row still mark the model's row,
/// and recorded picks for any level still rank it.
#[test]
fn effort_step_old_effort_keyed_favorites_and_usage_match_the_model_row() {
    with_temp_jcode_home(|| {
        let dir = crate::storage::app_config_dir().expect("config dir");
        std::fs::create_dir_all(&dir).unwrap();
        let old_key = "gpt-5.5\u{1f}OpenAI\u{1f}openai-oauth\u{1f}high";
        std::fs::write(
            dir.join("model_picker_favorites.json"),
            serde_json::json!({ "version": 1, "favorites": [old_key] }).to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("model_picker_usage.json"),
            serde_json::json!({
                "version": 1,
                "selections": {
                    old_key: { "count": 2, "last_selected_unix_secs": 1 },
                    "gpt-5.5\u{1f}OpenAI\u{1f}openai-oauth\u{1f}low":
                        { "count": 1, "last_selected_unix_secs": 2 },
                },
            })
            .to_string(),
        )
        .unwrap();

        let mut app = create_test_app();
        configure_test_remote_models_with_openai_recommendations(&mut app);
        app.open_model_picker();
        let picker = app.inline_interactive_state.as_ref().unwrap();
        let row = picker
            .entries
            .iter()
            .find(|entry| entry.name == "gpt-5.5")
            .expect("gpt-5.5 row");
        assert!(
            row.is_favorite,
            "the old effort-keyed favorite marks the row"
        );
        assert_eq!(row.usage_score, 350, "picks at every level count");
    });
}

/// Save-default (Ctrl+O) on a model with a reasoning ladder opens the same
/// level step and saves model + chosen level. Esc there saves nothing.
#[test]
fn effort_step_save_default_saves_model_and_chosen_level() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models_with_openai_recommendations(&mut app);
        app.open_model_picker();
        select_model_row(&mut app, "claude-opus-4-8", "claude-oauth");

        app.handle_key(KeyCode::Char('o'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(
            effort_step_names(&app).contains(&"xhigh".to_string()),
            "Ctrl+O opens the level step"
        );
        press(&mut app, KeyCode::Esc);
        assert!(
            crate::config::Config::load()
                .provider
                .default_model
                .is_none(),
            "Esc saves nothing"
        );

        app.handle_key(KeyCode::Char('o'), KeyModifiers::CONTROL)
            .unwrap();
        select_step_row(&mut app, "max");
        press(&mut app, KeyCode::Enter);

        let config = crate::config::Config::load();
        assert_eq!(
            config.provider.default_model.as_deref(),
            Some("claude-oauth:claude-opus-4-8")
        );
        assert_eq!(
            config.provider.anthropic_reasoning_effort.as_deref(),
            Some("max")
        );
        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("back in the model list");
        assert!(picker.effort_step.is_none());
        assert!(picker.entries[picker.filtered[picker.selected]].is_default);
        assert!(
            app.pending_route_selection.is_none(),
            "saving does not switch"
        );
    });
}

/// The same model through a different route is not the current route: its
/// level step starts on the saved default for the family, not on the level
/// the active route happens to run at.
#[test]
fn effort_step_other_route_of_the_current_model_uses_the_saved_level() {
    with_temp_jcode_home(|| {
        crate::config::Config::set_openai_reasoning_effort(Some("xhigh")).unwrap();
        crate::config::invalidate_config_cache();
        let mut app = create_test_app();
        configure_test_remote_models_with_openai_recommendations(&mut app);
        app.remote_model_options.push(crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "gpt-5.2".to_string(),
            provider: "OpenAI".to_string(),
            api_method: "openai-api-key".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        });
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_reasoning_effort = Some("low".to_string());
        app.session.route_api_method = Some("openai-oauth".to_string());
        app.open_model_picker();

        select_model_row(&mut app, "gpt-5.2", "openai-oauth");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            selected_row_name(&app),
            "low",
            "the active route keeps its level"
        );

        press(&mut app, KeyCode::Esc);
        select_model_row(&mut app, "gpt-5.2", "openai-api-key");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            selected_row_name(&app),
            "xhigh",
            "another route of the same model starts on the saved level"
        );
    });
}

/// A route load that finishes while the level step is open must not reopen
/// the model list after the user confirms a level.
#[test]
fn effort_step_confirming_a_level_drops_a_pending_route_load() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models_with_openai_recommendations(&mut app);
        app.open_model_picker();
        select_model_row(&mut app, "claude-opus-4-8", "claude-oauth");
        press(&mut app, KeyCode::Enter);
        assert!(
            app.inline_interactive_state
                .as_ref()
                .is_some_and(|picker| picker.effort_step.is_some()),
            "level step open"
        );

        // A background route load completes while the step is open.
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(ModelPickerRoutesResult {
            outcome: ModelPickerBuildOutcome::Built {
                entries: Vec::new(),
                model_count: 0,
                routes: app.remote_model_options.clone(),
            },
        }))
        .unwrap();
        // Same signature the picker computes, so the load counts as current.
        let current_model = app.remote_provider_model.clone().unwrap_or_default();
        let efforts = super::super::inferred_reasoning_efforts(
            app.remote_provider_name.as_deref(),
            app.remote_provider_model.as_deref(),
        );
        let config = crate::config::config();
        let signature = app.model_picker_cache_signature(
            &current_model,
            config.provider.default_model.clone(),
            config.provider.default_provider.clone(),
            app.remote_reasoning_effort.clone(),
            &efforts,
        );
        app.pending_model_picker_load = Some(PendingModelPickerLoad {
            store_remote_routes: true,
            request_id: app.model_picker_load_request_id,
            signature,
            picker_started: std::time::Instant::now(),
            receiver: rx,
        });

        press(&mut app, KeyCode::Enter);
        assert!(
            app.inline_interactive_state.is_none(),
            "confirming closes the picker"
        );
        app.poll_model_picker_load();
        assert!(
            app.inline_interactive_state.is_none(),
            "the finished route load must not reopen the model list"
        );
    });
}

#[test]
fn effort_step_catalog_refresh_returns_to_updated_models_without_losing_filter() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.open_model_picker();
    select_model_row(&mut app, "gpt-5.5", "openai-oauth");
    press(&mut app, KeyCode::Enter);
    app.refresh_open_model_picker_after_catalog_update();
    let step = app
        .inline_interactive_state
        .as_ref()
        .unwrap()
        .effort_step
        .as_ref()
        .unwrap();
    let expected_filter = step.parent.filter.clone();
    assert!(
        app.inline_interactive_state
            .as_ref()
            .unwrap()
            .effort_step
            .is_some()
    );
    press(&mut app, KeyCode::Esc);
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(picker.effort_step.is_none());
    assert_eq!(picker.filter, expected_filter);
    assert!(picker.entries.iter().any(|entry| entry.name == "gpt-5.5"));
}

fn r24_api_key_alias_app() -> App {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.remote_provider_name = Some("OpenAI".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::ApiKey);
    app.remote_reasoning_effort = Some("low".into());
    app.remote_model_options
        .retain(|route| route.model != "gpt-5.2");
    for (provider, api_method) in [("OpenAI", "openai-api-key"), ("auto", "openrouter")] {
        app.remote_model_options.push(crate::provider::ModelRoute {
            model: "gpt-5.2".into(),
            provider: provider.into(),
            api_method: api_method.into(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
            catalog_metadata: None,
        });
    }
    assert_eq!(
        app.current_route_api_method().as_deref(),
        Some("openai-api")
    );
    app
}

#[test]
fn r24_route_alias_keeps_manual_effort_with_its_transport() {
    with_temp_jcode_home(|| {
        crate::config::Config::set_openai_reasoning_effort(Some("xhigh")).unwrap();
        for include_current in [true, false] {
            let mut app = r24_api_key_alias_app();
            if !include_current {
                app.remote_model_options
                    .retain(|route| route.api_method != "openai-api-key");
            }
            app.open_model_picker();
            select_model_row(&mut app, "gpt-5.2", "openrouter");
            press(&mut app, KeyCode::Enter);
            assert_eq!(
                selected_row_name(&app),
                "high",
                "another transport starts on its own level"
            );
            assert!(
                app.pending_route_selection.is_none(),
                "manual choice still waits for confirmation"
            );
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.pending_reasoning_effort.as_deref(), Some("high"));
            assert_eq!(
                app.pending_route_selection.as_ref().unwrap().api_method,
                "openrouter"
            );
            if include_current {
                app.open_model_picker();
                select_model_row(&mut app, "gpt-5.2", "openai-api-key");
                press(&mut app, KeyCode::Enter);
                assert_eq!(
                    selected_row_name(&app),
                    "low",
                    "the active API-key alias keeps its session level"
                );
            }
        }
    });
}

#[test]
fn r24_route_alias_favorite_confirms_the_selected_transports_level() {
    with_temp_jcode_home(|| {
        crate::config::Config::set_openai_reasoning_effort(Some("xhigh")).unwrap();
        let mut app = r24_api_key_alias_app();
        app.open_model_picker();
        select_model_row(&mut app, "gpt-5.2", "openrouter");
        app.handle_key(KeyCode::Char('n'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(
            app.inline_interactive_state
                .as_ref()
                .unwrap()
                .selected_entry()
                .unwrap()
                .is_favorite
        );
        press(&mut app, KeyCode::Esc);
        assert!(app.inline_interactive_state.is_none());
        app.cycle_model_favorite_hotkey();
        assert!(
            app.inline_interactive_state.is_none(),
            "favorite cycling confirms the level"
        );
        assert_eq!(
            app.pending_route_selection.as_ref().unwrap().api_method,
            "openrouter"
        );
        assert_eq!(app.pending_reasoning_effort.as_deref(), Some("high"));
    });
}

#[test]
fn r24_route_alias_unknown_current_transport_retains_the_current_level() {
    with_temp_jcode_home(|| {
        for method in [None, Some("remote-catalog"), Some("current")] {
            let mut app = r24_api_key_alias_app();
            app.remote_provider_name = None;
            app.remote_resolved_credential = None;
            app.session.route_api_method = method.map(str::to_owned);
            app.remote_model_options
                .retain(|route| route.api_method == "openai-api-key");
            app.remote_available_entries = vec!["gpt-5.2".into()];
            app.open_model_picker();
            assert_eq!(app.current_route_api_method().as_deref(), method);
            enter_and_confirm_level(&mut app);
            assert_eq!(app.pending_reasoning_effort.as_deref(), Some("low"));
        }
    });
}
