// Purpose: Save, inherit and clear agent preferences in session and global scopes.
// Invariants: Keep session choices out of global settings and defer remote feedback changes to the server.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn test_agents_review_picker_saves_session_override_without_global_write() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models(&mut app);
        let config_path = crate::storage::jcode_dir().unwrap().join("config.toml");
        let config_before = std::fs::read(&config_path).ok();
        app.open_agent_model_picker(crate::tui::AgentModelTarget::Review);
        app.is_remote = false;

        let selected = app
            .inline_interactive_state
            .as_ref()
            .and_then(|picker| {
                picker.filtered.iter().position(|&idx| {
                    matches!(
                        picker.entries[idx].action,
                        crate::tui::PickerAction::AgentModelChoice {
                            target: crate::tui::AgentModelTarget::Review,
                            clear_override: false,
                        }
                    ) && picker.entries[idx].name != "inherit coordinator"
                })
            })
            .expect("review picker should include at least one model option");
        app.inline_interactive_state.as_mut().unwrap().selected = selected;
        let selected_model_idx = app.inline_interactive_state.as_ref().unwrap().filtered[selected];
        app.inline_interactive_state.as_mut().unwrap().entries[selected_model_idx].options[0]
            .available = true;

        let expected = {
            let picker = app.inline_interactive_state.as_ref().unwrap();
            let entry = &picker.entries[picker.filtered[selected]];
            let base = entry.name.clone();
            let route = &entry.options[entry.selected_option];
            if route.api_method == "copilot" {
                format!("copilot:{}", base)
            } else if route.api_method == "cursor" {
                format!("cursor:{}", base)
            } else if route.api_method == "openai-oauth" {
                format!("openai-oauth:{}", base)
            } else if route.api_method == "openai-api" {
                format!("openai-api:{}", base)
            } else if route.api_method == "claude-oauth" {
                format!("claude-oauth:{}", base)
            } else if route.api_method == "claude-api" && route.provider == "Anthropic" {
                format!("claude-api:{}", base)
            } else if route.api_method == "bedrock" {
                format!("bedrock:{}", base)
            } else if route.api_method == "openrouter" && route.provider != "auto" {
                let catalog_model = crate::provider::openrouter_catalog_model_id(&base)
                    .unwrap_or_else(|| base.clone());
                format!("{}@{}", catalog_model, route.provider)
            } else {
                base
            }
        };

        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .expect("save agent model override");

        let cfg = crate::config::Config::load();
        assert_eq!(cfg.autoreview.model, None);
        assert_eq!(
            app.session
                .agent_model_overrides
                .get("review")
                .map(String::as_str),
            Some(expected.as_str())
        );
        assert_eq!(std::fs::read(config_path).ok(), config_before);
        assert!(app.inline_interactive_state.is_none());
    });
}

/// Ctrl+G in an `/agents` view switches scope in place, and Enter then
/// writes only that scope: global changes config, session changes the
/// session override.
#[test]
fn test_agents_ctrl_g_toggles_scope_and_saves_to_the_chosen_scope() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models(&mut app);
        app.input = "/agents review".into();
        app.submit_input();
        assert!(!app.agent_models_global_scope);

        // Toggle to the global default and pick "inherit coordinator". The
        // reopen reads the remote catalog configured above.
        app.handle_inline_interactive_key(KeyCode::Char('g'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(app.agent_models_global_scope);
        app.is_remote = false;
        let picker = app.inline_interactive_state.as_mut().expect("still open");
        assert!(
            picker.entries.iter().any(|entry| entry
                .options
                .iter()
                .any(|option| option.detail.starts_with("[global]"))),
            "reopened in global scope"
        );
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| picker.entries[*idx].name == "inherit coordinator")
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            crate::config::Config::load().autoreview.model.as_deref(),
            Some("inherit")
        );
        assert!(app.session.agent_model_overrides.is_empty());

        // The role list toggles too, and the next save stays in session scope.
        app.input = "/agents default".into();
        app.submit_input();
        assert!(app.agent_models_global_scope);
        app.handle_inline_interactive_key(KeyCode::Char('g'), KeyModifiers::CONTROL)
            .unwrap();
        assert!(!app.agent_models_global_scope);
        let roles = app.inline_interactive_state.as_ref().expect("role list");
        assert!(roles.is_agent_target_picker());
        assert!(
            roles
                .entries
                .iter()
                .all(|entry| entry.name.ends_with("[session]"))
        );
        configure_test_remote_models(&mut app);
        app.open_agent_model_picker(crate::tui::AgentModelTarget::Review);
        app.is_remote = false;
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| picker.entries[*idx].name == "inherit coordinator")
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            app.session
                .agent_model_overrides
                .get("review")
                .map(String::as_str),
            Some("inherit")
        );
    });
}

#[test]
fn test_agents_global_scope_and_distinct_session_clear_and_inherit() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models(&mut app);
        // Remote global changes belong to the server: this client must not
        // write its own config (the server write is sent by key handling).
        app.input = "/agents default review".into();
        app.submit_input();
        assert!(app.agent_models_global_scope);
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| picker.entries[*idx].name == "inherit coordinator")
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert_eq!(crate::config::Config::load().autoreview.model, None);
        assert!(app.session.agent_model_overrides.is_empty());

        // Locally, the global scope still saves this machine's config.
        app.input = "/agents default review".into();
        app.submit_input();
        app.is_remote = false;
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| picker.entries[*idx].name == "inherit coordinator")
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            crate::config::Config::load().autoreview.model.as_deref(),
            Some("inherit")
        );
        assert!(app.session.agent_model_overrides.is_empty());
        configure_test_remote_models(&mut app);

        app.input = "/agents review".into();
        app.submit_input();
        assert!(!app.agent_models_global_scope);
        app.is_remote = false;
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| picker.entries[*idx].name == "inherit coordinator")
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert_eq!(
            app.session
                .agent_model_overrides
                .get("review")
                .map(String::as_str),
            Some("inherit")
        );
        configure_test_remote_models(&mut app);
        app.open_agent_model_picker(crate::tui::AgentModelTarget::Review);
        app.is_remote = false;
        let picker = app.inline_interactive_state.as_mut().unwrap();
        picker.selected = picker
            .filtered
            .iter()
            .position(|idx| {
                matches!(
                    picker.entries[*idx].action,
                    crate::tui::PickerAction::AgentModelChoice {
                        clear_override: true,
                        ..
                    }
                )
            })
            .unwrap();
        app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::NONE)
            .unwrap();
        assert!(app.session.agent_model_overrides.is_empty());
        assert_eq!(
            crate::config::Config::load().autoreview.model.as_deref(),
            Some("inherit")
        );
    });
}

#[test]
fn test_agents_remote_feedback_defers_session_global_and_inherit_to_server() {
    with_temp_jcode_home(|| {
        let auth_path = crate::storage::jcode_dir()
            .unwrap()
            .join("openai-auth.json");
        std::fs::write(
            auth_path,
            serde_json::json!({
                "openai_accounts": [{
                    "label": "review-test", "access_token": "at_test",
                    "refresh_token": "rt_test", "account_id": "acct_test"
                }],
                "active_openai_account": "review-test"
            })
            .to_string(),
        )
        .unwrap();
        assert!(super::commands::preferred_one_shot_review_override().is_some());
        let mut config = crate::config::Config::load();
        config.autoreview.model = Some("claude-api:global-review".into());
        config.autojudge.model = Some("claude-api:global-judge".into());
        config.save().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (command, role) in [
            ("/review", "review"),
            ("/judge", "judge"),
            ("/autoreview now", "review"),
            ("/autojudge now", "judge"),
        ] {
            for override_model in [Some("openai-api:session-worker"), Some("inherit"), None] {
                let mut app = create_test_app();
                app.session
                    .set_agent_model_override(role, override_model.map(str::to_string))
                    .unwrap();
                app.is_remote = true;
                app.is_processing = true;
                app.input = command.to_string();
                app.cursor_pos = app.input.len();
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                rt.block_on(app.handle_remote_key(
                    KeyCode::Enter,
                    KeyModifiers::empty(),
                    &mut remote,
                ))
                .unwrap();
                assert_eq!(
                    app.pending_split_model_override.as_deref(),
                    None,
                    "{command} with {override_model:?} must resolve on the server"
                );
                assert!(
                    app.pending_split_provider_key_override.is_none(),
                    "configured routing must not acquire the legacy preferred reviewer pin"
                );
            }
        }
        config.autoreview.model = Some("inherit".into());
        config.autojudge.model = Some("inherit".into());
        config.save().unwrap();
        for (command, role) in [("/review", "review"), ("/judge", "judge")] {
            let mut app = create_test_app();
            app.session.set_agent_model_override(role, None).unwrap();
            app.is_remote = true;
            app.is_processing = true;
            app.input = command.to_string();
            app.cursor_pos = app.input.len();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
                .unwrap();
            assert!(
                app.pending_split_model_override.is_none(),
                "{command} must honor global inherit"
            );
            assert!(app.pending_split_provider_key_override.is_none());
        }
    });
}

#[path = "part_02/model_completion.rs"]
mod model_completion;
