// Purpose: Check staged effort, route vocabulary and the model switch notice.
// Invariants: Apply only supported reasoning levels and omit placeholder route details.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/picker_effort_routes.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── external: crossterm [test]
use super::*;

/// Regression for issue #427: choosing a model and a reasoning level (e.g.
/// gpt-5.5 at high) in the remote model picker must stage the chosen effort
/// alongside the pending model switch. Previously only the model spec was
/// staged, so the server kept its configured default effort (low) and the
/// session silently ran gpt-5.5 at low effort.
#[test]
fn test_model_picker_effort_variant_selection_stages_effort_in_remote_mode() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);

    app.open_model_picker();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");

    let entry_idx = picker
        .entries
        .iter()
        .position(|m| m.name == "gpt-5.5")
        .expect("gpt-5.5 should be in picker");
    assert!(
        picker.entries[entry_idx].effort.is_none(),
        "model rows carry no effort; it is picked in the level step"
    );

    let filtered_pos = picker
        .filtered
        .iter()
        .position(|&i| i == entry_idx)
        .expect("gpt-5.5 should be in filtered list");
    app.inline_interactive_state.as_mut().unwrap().selected = filtered_pos;

    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    {
        let picker = app.inline_interactive_state.as_mut().expect("level step");
        assert!(picker.effort_step.is_some(), "Enter opens the level step");
        picker.selected = picker
            .entries
            .iter()
            .position(|entry| entry.effort.as_deref() == Some("high"))
            .expect("high level row");
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    assert!(
        app.inline_interactive_state.is_none(),
        "picker should close"
    );
    assert!(
        app.pending_route_selection.is_some(),
        "model switch should be staged for the remote dispatcher"
    );
    assert_eq!(
        app.pending_reasoning_effort.as_deref(),
        Some("high"),
        "the picked level must be staged so it reaches the server (issue #427)"
    );
}

#[test]
fn test_model_picker_effort_variants_follow_each_route_vocabulary() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.remote_model_options.push(crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "gpt-5.5".to_string(),
        provider: "OpenRouter".to_string(),
        api_method: "openrouter".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    });

    app.open_model_picker();
    // The level step lists the ladder of the picked route only.
    let levels_for = |app: &mut App, api_method: &str| -> Vec<String> {
        {
            let picker = app.inline_interactive_state.as_mut().expect("picker open");
            picker.selected = picker
                .filtered
                .iter()
                .position(|&i| {
                    picker.entries[i].name == "gpt-5.5"
                        && picker.entries[i]
                            .active_option()
                            .is_some_and(|route| route.api_method == api_method)
                })
                .expect("gpt-5.5 row for route");
            picker.column = picker.max_navigable_column();
        }
        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        let levels = app
            .inline_interactive_state
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .filter_map(|entry| entry.effort.clone())
            .collect();
        app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();
        levels
    };

    let native = levels_for(&mut app, "openai-oauth");
    let openrouter = levels_for(&mut app, "openrouter");
    assert!(native.iter().any(|e| e == "max"));
    assert!(native.iter().any(|e| e == "minimal"));
    assert!(openrouter.iter().any(|e| e == "xhigh"));
    assert!(openrouter.iter().any(|e| e == "minimal"));
    assert!(
        !openrouter.iter().any(|e| e == "max"),
        "OpenRouter must not advertise max as a distinct rung because it aliases xhigh"
    );
    assert!(
        !native
            .iter()
            .chain(&openrouter)
            .any(|e| e.starts_with("swarm")),
        "swarm modes are not reasoning levels"
    );
}

/// Routes whose runtime cannot apply a reasoning effort (e.g. Copilot) switch
/// at once without a level step and must not stage a reasoning effort, even
/// for models that have an effort ladder on other routes.
#[test]
fn test_model_picker_plain_selection_stages_no_effort_in_remote_mode() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    // A Copilot-backed route cannot apply per-request reasoning effort, so it
    // must render as a plain row (issue #458 route gating).
    app.remote_model_options.push(crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "claude-opus-4-8".to_string(),
        provider: "Copilot".to_string(),
        api_method: "copilot".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    });

    app.open_model_picker();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should be open");

    let entry_idx = picker
        .entries
        .iter()
        .position(|m| {
            m.name == "claude-opus-4-8"
                && m.active_option()
                    .is_some_and(|route| route.api_method == "copilot")
        })
        .expect("claude-opus-4-8 via Copilot should be in picker");

    let filtered_pos = picker
        .filtered
        .iter()
        .position(|&i| i == entry_idx)
        .expect("claude-opus-4-8 should be in filtered list");
    app.inline_interactive_state.as_mut().unwrap().selected = filtered_pos;

    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    assert!(
        app.inline_interactive_state.is_none(),
        "picker should close"
    );
    assert!(
        app.pending_reasoning_effort.is_none(),
        "plain rows must not override the server's effort"
    );
}

#[test]
fn test_model_switch_notice_omits_placeholder_route_details() {
    // Selecting a model whose chosen row is a placeholder ("remote-catalog")
    // must not advertise a bogus provider/method or the "refreshing route
    // details…" text; those describe a catalog still being refreshed.
    with_temp_jcode_home(|| {
        let model = "placeholder-only-model";
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("Some Server".to_string());
        app.remote_provider_model = Some("other-model".to_string());
        app.remote_available_entries = vec![model.to_string()];
        app.remote_model_options = vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: model.to_string(),
            provider: "Some Server".to_string(),
            api_method: "remote-catalog".to_string(),
            available: true,
            detail: "refreshing route details…".to_string(),
            usage: None,
            cheapness: None,
        }];

        app.open_model_picker();
        // Placeholder-only entries also get real routes synthesized, so locate
        // the entry/option pair that is still the placeholder and pick it.
        let (entry_idx, option_idx) = {
            let picker = app
                .inline_interactive_state
                .as_ref()
                .expect("model picker should be open");
            picker
                .entries
                .iter()
                .enumerate()
                .find_map(|(entry_idx, entry)| {
                    entry
                        .options
                        .iter()
                        .position(|route| route.api_method == "remote-catalog")
                        .map(|option_idx| (entry_idx, option_idx))
                })
                .expect("a placeholder route option should be present")
        };
        let filtered_pos = app
            .inline_interactive_state
            .as_ref()
            .unwrap()
            .filtered
            .iter()
            .position(|&i| i == entry_idx)
            .expect("placeholder entry should be in the filtered list");
        {
            let picker = app.inline_interactive_state.as_mut().unwrap();
            picker.selected = filtered_pos;
            picker.entries[entry_idx].selected_option = option_idx;
        }

        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();

        let notice = app
            .status_notice
            .as_ref()
            .map(|(text, _)| text.clone())
            .expect("a model switch notice should be set");
        assert!(!notice.contains("remote-catalog"), "got {notice}");
        assert!(!notice.contains("refreshing route details"), "got {notice}");
        assert!(notice.starts_with("Model → "), "got {notice}");
        assert!(!notice.contains(" via "), "got {notice}");
    });
}
