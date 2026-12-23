// Purpose: Populate remote route and effort choices and exercise agent target and preview parsing.
// Invariants: Use provider defaults when an inherited model is unknown and keep explicit OpenRouter route data available.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_catalog.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/side_panel_input_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// └── crates/jcode-tui/src/tui/mod.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/picker_route_priority.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/picker_effort_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// └── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
include!("side_panel_input_tests.rs");

fn configure_test_remote_models(app: &mut App) {
    app.is_remote = true;
    app.remote_provider_model = Some("gpt-5.3-codex".to_string());
    app.remote_available_entries = vec!["gpt-5.3-codex".to_string(), "gpt-5.2-codex".to_string()];
}

fn configure_test_remote_models_with_openai_recommendations(app: &mut App) {
    app.is_remote = true;
    app.remote_provider_model = Some("gpt-5.2".to_string());
    app.remote_available_entries = vec![
        "gpt-5.2".to_string(),
        "gpt-5.5".to_string(),
        "gpt-5.4".to_string(),
        "gpt-5.4-pro".to_string(),
        "gpt-5.3-codex-spark".to_string(),
        "gpt-5.3-codex".to_string(),
        "claude-opus-4-8".to_string(),
        jcode_provider_core::DEFAULT_OPENAI_MODEL.to_string(),
        jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string(),
    ];
    app.remote_model_options = app
        .remote_available_entries
        .iter()
        .filter(|model| {
            model.as_str() != "claude-opus-4-8"
                && model.as_str() != jcode_provider_core::DEFAULT_CLAUDE_MODEL
        })
        .cloned()
        .map(|model| crate::provider::ModelRoute {
            catalog_metadata: None,
            model,
            provider: "OpenAI".to_string(),
            api_method: "openai-oauth".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        })
        .collect();
    app.remote_model_options.push(crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "claude-opus-4-8".to_string(),
        provider: "Anthropic".to_string(),
        api_method: "claude-oauth".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    });
    app.remote_model_options.push(crate::provider::ModelRoute {
        catalog_metadata: None,
        model: "claude-opus-4-8".to_string(),
        provider: "Anthropic".to_string(),
        api_method: "claude-api".to_string(),
        available: true,
        detail: String::new(),
        usage: None,
        cheapness: None,
    });
    for api_method in ["claude-oauth", "claude-api"] {
        app.remote_model_options.push(crate::provider::ModelRoute {
            catalog_metadata: None,
            model: jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string(),
            provider: "Anthropic".to_string(),
            api_method: api_method.to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        });
    }
}

fn configure_test_remote_openrouter_provider_routes(app: &mut App) {
    app.is_remote = true;
    app.remote_provider_name = Some("openrouter".to_string());
    app.remote_provider_model = Some("anthropic/claude-sonnet-4".to_string());
    app.remote_available_entries = vec!["anthropic/claude-sonnet-4".to_string()];
    app.remote_model_options = vec![
        crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "auto".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "→ Fireworks".to_string(),
            usage: None,
            cheapness: None,
        },
        crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "Fireworks".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        },
        crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "anthropic/claude-sonnet-4".to_string(),
            provider: "OpenAI".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        },
    ];
}

#[test]
fn test_model_picker_preview_filter_parsing() {
    assert_eq!(
        App::model_picker_preview_filter("/model"),
        Some(String::new())
    );
    assert_eq!(
        App::model_picker_preview_filter("/model   gpt-5"),
        Some("gpt-5".to_string())
    );
    assert_eq!(
        App::model_picker_preview_filter("   /models codex"),
        Some("codex".to_string())
    );
    assert_eq!(App::model_picker_preview_filter("/modelx"), None);
    assert_eq!(App::model_picker_preview_filter("hello /model"), None);
}

#[test]
fn test_login_picker_preview_filter_parsing() {
    assert_eq!(
        App::login_picker_preview_filter("/login"),
        Some(String::new())
    );
    assert_eq!(
        App::login_picker_preview_filter("/login   zai"),
        Some("zai".to_string())
    );
    assert_eq!(App::login_picker_preview_filter("/loginx"), None);
    assert_eq!(App::login_picker_preview_filter("hello /login"), None);
}

#[test]
fn test_agents_command_opens_agent_picker() {
    let mut app = create_test_app();
    app.input = "/agents".to_string();

    app.submit_input();

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("/agents should open the agent picker");
    assert!(
        picker
            .entries
            .iter()
            .any(|entry| entry.name == "Code review [session]")
    );
    assert!(picker.entries.iter().any(|entry| matches!(
        entry.action,
        crate::tui::PickerAction::AgentTarget(crate::tui::AgentModelTarget::Swarm)
    )));
    let swarm_entry = picker
        .entries
        .iter()
        .find(|entry| {
            matches!(
                entry.action,
                crate::tui::PickerAction::AgentTarget(crate::tui::AgentModelTarget::Swarm)
            )
        })
        .expect("swarm entry");
    assert!(swarm_entry.options[0].detail.contains("/swarm-prompt"));
}

#[test]
fn test_agents_command_suggestions_include_targets() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/agents re");
    assert!(suggestions.iter().any(|(cmd, _)| cmd == "/agents review"));
}

#[test]
fn test_swarm_prompt_command_is_discoverable_in_suggestions_and_help() {
    let app = create_test_app();
    let suggestions = app.get_suggestions_for("/swarm-pro");
    assert!(
        suggestions
            .iter()
            .any(|(command, _)| command == "/swarm-prompt")
    );

    let help = app
        .command_help("swarm-prompt")
        .expect("/swarm-prompt should have detailed help");
    assert!(help.contains("/swarm-prompt"));
    assert!(help.contains(".jcode/swarm-prompt.md"));
    assert!(help.contains("Restart or reload Jcode"));
}

#[test]
fn test_agents_picker_uses_provider_default_when_inherited_model_is_unknown() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.open_agents_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("/agents should open the agent picker");
        let swarm_entry = picker
            .entries
            .iter()
            .find(|entry| {
                matches!(
                    entry.action,
                    crate::tui::PickerAction::AgentTarget(crate::tui::AgentModelTarget::Swarm)
                )
            })
            .expect("swarm entry should exist");

        assert_eq!(swarm_entry.options[0].provider, "provider default");
    });
}

#[test]
fn test_agent_model_picker_inherit_row_uses_provider_default_when_inherited_model_is_unknown() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models(&mut app);
        app.open_agent_model_picker(crate::tui::AgentModelTarget::Swarm);

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("agent model picker should open");
        let inherit_entry = picker.entries.first().expect("inherit row should exist");

        assert_eq!(inherit_entry.name, "use global default [session]");
        assert!(matches!(
            inherit_entry.action,
            crate::tui::PickerAction::AgentModelChoice {
                target: crate::tui::AgentModelTarget::Swarm,
                clear_override: true,
            }
        ));
    });
}

include!("panel_image_preview.rs");

#[path = "part_01_additional_tests.rs"]
mod additional_test_side_diagram_uses_left_splitter_instead_of_rounded_box;

#[path = "part_01/command_catalog.rs"]
mod command_catalog;
#[path = "part_01/command_navigation.rs"]
mod command_navigation;
#[path = "part_01/wheel_routing.rs"]
mod wheel_routing;
