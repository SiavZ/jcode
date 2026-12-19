// Purpose: Exercise direct provider recovery, Bedrock defaults, interleave editing and shell output.
// Invariants: Preserve explicit routes and pending images and submit shell commands even while processing.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_editing.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/composer_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/local_submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/picker_effort_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/provider_route_picker_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/speed_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/subscription_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: crossterm [test]
include!("provider_route_picker_tests.rs");

#[test]
fn test_remote_hydrated_catalog_restores_missing_direct_bedrock_route() {
    with_temp_jcode_home(|| {
        let previous_enable = jcode_env::var_os("JCODE_BEDROCK_ENABLE");
        crate::env::set_var("JCODE_BEDROCK_ENABLE", "1");
        crate::auth::AuthStatus::invalidate_cache();

        let model = "amazon.nova-pro-v1:0";
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_available_entries = vec![model.to_string()];
        app.remote_model_options = vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: model.to_string(),
            provider: "OpenAI".to_string(),
            api_method: "remote-catalog".to_string(),
            available: true,
            detail: "compacted route snapshot".to_string(),
            usage: None,
            cheapness: None,
        }];

        app.open_model_picker();

        match previous_enable {
            Some(value) => crate::env::set_var("JCODE_BEDROCK_ENABLE", value),
            None => crate::env::remove_var("JCODE_BEDROCK_ENABLE"),
        }
        crate::auth::AuthStatus::invalidate_cache();

        assert!(app.remote_model_options.iter().any(|route| {
            route.model == model
                && route.provider == "AWS Bedrock"
                && route.api_method == "bedrock"
                && route.available
        }));
        assert!(app.remote_model_options.iter().any(|route| {
            route.model == model
                && route.provider == "OpenAI"
                && route.api_method == "remote-catalog"
        }));
    });
}

#[test]
fn test_remote_current_fpt_live_model_uses_fpt_route_not_copilot_without_cache() {
    with_temp_jcode_home(|| {
        crate::env::set_var("FPT_API_KEY", "test-fpt-key");

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_provider_name = Some("FPT AI Marketplace".to_string());
        app.remote_available_entries = vec!["GLM-5.1".to_string()];
        app.remote_model_options.clear();

        let routes = app.build_remote_model_routes_fallback();

        assert!(
            routes.iter().any(|route| {
                route.model == "GLM-5.1"
                    && route.provider == "FPT AI Marketplace"
                    && route.api_method == "openai-compatible:fpt"
            }),
            "FPT current-provider live model should use FPT route, got {routes:?}"
        );
        assert!(
            !routes
                .iter()
                .any(|route| route.model == "GLM-5.1" && route.api_method == "copilot"),
            "FPT current-provider live model must not be guessed as Copilot: {routes:?}"
        );

        crate::env::remove_var("FPT_API_KEY");
    });
}

#[test]
fn test_remote_fallback_claude_model_gets_api_key_route_without_oauth() {
    // A newly released Claude model can reach the picker via the names-only
    // catalog fallback (oversized route frames are downgraded to model names).
    // With only ANTHROPIC_API_KEY configured, the fallback must synthesize a
    // claude-api route; previously it only ever emitted claude-oauth routes.
    with_temp_jcode_home(|| {
        crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test-key");
        crate::auth::AuthStatus::invalidate_cache();

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_available_entries = vec!["claude-fable-5".to_string()];
        app.remote_model_options.clear();

        let routes = app.build_remote_model_routes_fallback();

        assert!(
            routes.iter().any(|route| {
                route.model == "claude-fable-5"
                    && route.provider == "Anthropic"
                    && route.api_method == "claude-api"
                    && route.available
            }),
            "claude model with only an API key should get a claude-api fallback route, got {routes:?}"
        );

        crate::env::remove_var("ANTHROPIC_API_KEY");
        crate::auth::AuthStatus::invalidate_cache();
    });
}

#[test]
fn test_remote_cached_oauth_only_claude_route_gains_api_key_route_in_picker() {
    struct AnthropicApiKeyGuard(Option<String>);

    impl Drop for AnthropicApiKeyGuard {
        fn drop(&mut self) {
            if let Some(value) = self.0.take() {
                crate::env::set_var("ANTHROPIC_API_KEY", value);
            } else {
                crate::env::remove_var("ANTHROPIC_API_KEY");
            }
            crate::auth::AuthStatus::invalidate_cache();
        }
    }

    // A stale persisted catalog can carry an OAuth-only route for a newly
    // released Claude model. When an Anthropic API key is configured, opening
    // the picker must add the claude-api route instead of trusting the stale
    // single-route cache forever.
    with_temp_jcode_home(|| {
        let _api_key_guard = AnthropicApiKeyGuard(jcode_env::var("ANTHROPIC_API_KEY").ok());
        crate::env::set_var("ANTHROPIC_API_KEY", "sk-ant-test-key");
        crate::auth::AuthStatus::invalidate_cache();

        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_available_entries = vec!["claude-fable-5".to_string()];
        app.remote_model_options = vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "claude-fable-5".to_string(),
            provider: "Anthropic".to_string(),
            api_method: "claude-oauth".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        }];

        app.open_model_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should be open");
        let fable_entries = picker
            .entries
            .iter()
            .filter(|entry| {
                entry.name == "claude-fable-5" || entry.name.starts_with("claude-fable-5 (")
            })
            .collect::<Vec<_>>();
        assert!(!fable_entries.is_empty(), "fable should be in the picker");
        assert!(
            fable_entries.iter().any(|entry| entry
                .options
                .iter()
                .any(|option| option.api_method == "claude-api" && option.available)),
            "stale oauth-only cached route should be augmented with claude-api, got {:?}",
            fable_entries
        );
    });
}

#[path = "subscription_routes.rs"]
mod subscription_routes;

#[test]
fn test_model_picker_ctrl_b_bedrock_selection_saves_bedrock_default() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_available_entries = vec!["amazon.nova-pro-v1:0".to_string()];
        app.remote_model_options = vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "amazon.nova-pro-v1:0".to_string(),
            provider: "AWS Bedrock".to_string(),
            api_method: "bedrock".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        }];

        app.open_model_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should be open");
        let model_idx = picker
            .entries
            .iter()
            .position(|m| m.name == "amazon.nova-pro-v1:0")
            .expect("Bedrock model should be in picker");
        let filtered_pos = picker
            .filtered
            .iter()
            .position(|&i| i == model_idx)
            .expect("Bedrock model should be in filtered list");
        app.inline_interactive_state.as_mut().unwrap().selected = filtered_pos;

        // Ctrl+O replaced Ctrl+B so the picker no longer steals tmux's prefix.
        app.handle_key(KeyCode::Char('o'), KeyModifiers::CONTROL)
            .unwrap();

        let cfg = crate::config::Config::load();
        assert_eq!(
            cfg.provider.default_model.as_deref(),
            Some("bedrock:amazon.nova-pro-v1:0")
        );
        assert_eq!(cfg.provider.default_provider.as_deref(), Some("bedrock"));
    });
}

#[path = "composer_editing.rs"]
mod composer_editing;

#[path = "local_submission.rs"]
mod local_submission;

#[path = "composer_shortcuts.rs"]
mod composer_shortcuts;

#[path = "speed_selection.rs"]
mod speed_selection;

#[test]
fn test_retrieve_pending_message_prefers_pending_interleave_for_editing() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.queue_mode = false; // Enter=interleave, Ctrl+Enter=queue

    for c in "urgent".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();

    for c in "later".chars() {
        app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
            .unwrap();
    }
    app.handle_key(KeyCode::Enter, KeyModifiers::CONTROL)
        .unwrap();

    assert_eq!(app.interleave_message.as_deref(), Some("urgent"));
    assert_eq!(app.queued_count(), 1);

    app.retrieve_pending_message_for_edit();

    assert_eq!(app.input(), "urgent\n\nlater");
    assert_eq!(app.interleave_message.as_deref(), None);
    assert_eq!(app.queued_count(), 0);
}

#[test]
fn test_send_action_modes() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.queue_mode = false;

    assert_eq!(app.send_action(false), SendAction::Interleave);
    assert_eq!(app.send_action(true), SendAction::Queue);

    app.queue_mode = true;
    assert_eq!(app.send_action(false), SendAction::Queue);
    assert_eq!(app.send_action(true), SendAction::Interleave);

    app.is_processing = false;
    assert_eq!(app.send_action(false), SendAction::Submit);
}

#[test]
fn test_interleave_submission_preserves_pending_images() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.queue_mode = false;
    let png = paste_selection_test_png(&mut app, 84);
    input::insert_input_text(&mut app, " describe this");
    let images = vec![("image/png".to_string(), png)];

    assert!(input::handle_enter(&mut app));

    assert_eq!(app.interleave_message.as_deref(), Some(" describe this"));
    assert_eq!(app.interleave_images, images);
    assert!(app.pending_images.is_empty());
}

#[test]
fn test_send_action_submits_bang_commands_while_processing() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.input = "!pwd".to_string();

    assert_eq!(app.send_action(false), SendAction::Submit);
    assert_eq!(app.send_action(true), SendAction::Submit);
}

#[test]
fn test_handle_input_shell_completed_renders_markdown_blocks() {
    let mut app = create_test_app();
    let event = BusEvent::InputShellCompleted(InputShellCompleted {
        session_id: app.session.id.clone(),
        result: crate::message::InputShellResult {
            command: "ls -la".to_string(),
            cwd: Some("/tmp/project".to_string()),
            output: "Cargo.toml\nsrc\n".to_string(),
            exit_code: Some(0),
            duration_ms: 42,
            truncated: false,
            failed_to_start: false,
        },
    });

    super::local::handle_bus_event(&mut app, Ok(event));

    let rendered = app.display_messages().last().expect("shell result message");
    assert_eq!(rendered.role, "system");
    assert!(rendered.content.contains("Shell command"));
    assert!(rendered.content.contains("ls -la"));
    assert!(rendered.content.contains("Cargo.toml"));
    assert_eq!(
        app.status_notice(),
        Some("Shell command completed".to_string())
    );
}

#[path = "picker_effort_routes.rs"]
mod picker_effort_routes;

include!("catalog_refresh.rs");

#[path = "part_01_additional_tests.rs"]
mod additional_test_model_picker_copilot_selection_prefixes_model;
