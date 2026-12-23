// Purpose: Record local and remote choices while opening, confirming or cancelling an effort ladder.
// Invariants: Stage changes only on confirmation and immediately select models without a ladder.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/model_context_switching.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/chatgpt_web_efforts.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_browser.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step/effort_preferences.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// `/model` lists one row per model and route. Picking a model whose route has
// a reasoning ladder opens a short second step listing that route's levels
// (opencode style) instead of listing "model (low)", "model (high)", ...
// rows side by side.

/// Local provider that records the route and effort the picker applies.
#[derive(Clone, Default)]
struct EffortRecordingProvider {
    route: StdArc<StdMutex<Option<String>>>,
    effort: StdArc<StdMutex<Option<String>>>,
    levels: Option<&'static [&'static str]>,
}

#[async_trait::async_trait]
impl Provider for EffortRecordingProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("EffortRecordingProvider")
    }

    fn name(&self) -> &str {
        "effort-recording"
    }

    fn model(&self) -> String {
        "claude-opus-4-8".to_string()
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.effort.lock().unwrap().clone()
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        self.levels
            .unwrap_or(&["low", "medium", "high", "swarm", "swarm-deep"])
            .to_vec()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        *self.effort.lock().unwrap() = Some(effort.to_string());
        Ok(())
    }

    fn set_route_selection(&self, selection: &crate::provider::RouteSelection) -> Result<()> {
        *self.route.lock().unwrap() = Some(format!("{}:{}", selection.api_method, selection.model));
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn effort_step_names(app: &App) -> Vec<String> {
    let picker = app.inline_interactive_state.as_ref().expect("picker open");
    picker
        .filtered
        .iter()
        .map(|&i| picker.entries[i].name.clone())
        .collect()
}

#[test]
fn effort_command_unknown_default_bar_uses_highest_reasoning_rung() {
    let _guard = crate::storage::lock_test_env();
    let mut app = create_test_app();
    app.provider = Arc::new(EffortRecordingProvider::default());
    assert!(super::model_context::handle_model_command(
        &mut app,
        "/effort default"
    ));
    assert_eq!(
        app.status_notice.as_ref().map(|(text, _)| text.as_str()),
        Some(format!("Effort: default {}", super::helpers::effort_bar(2, 5)).as_str())
    );
}

#[test]
fn effort_cycle_without_ordinary_rung_never_activates_orchestration() {
    let _guard = crate::storage::lock_test_env();
    for levels in [&[][..], &["swarm"][..]] {
        let mut app = create_test_app();
        let provider = EffortRecordingProvider {
            levels: Some(levels),
            ..Default::default()
        };
        app.provider = Arc::new(provider.clone());
        app.cycle_effort(1);
        assert_eq!(provider.reasoning_effort(), None, "{levels:?}");
        assert_eq!(
            app.status_notice.as_ref().map(|(text, _)| text.as_str()),
            Some("Reasoning effort not available for this provider")
        );
    }
}

fn selected_row_name(app: &App) -> String {
    let picker = app.inline_interactive_state.as_ref().expect("picker open");
    picker.entries[picker.filtered[picker.selected]]
        .name
        .clone()
}

/// Select the row for `model` reached through `api_method`.
fn select_model_row(app: &mut App, model: &str, api_method: &str) {
    let picker = app.inline_interactive_state.as_mut().expect("picker open");
    let position = picker
        .filtered
        .iter()
        .position(|&i| {
            let entry = &picker.entries[i];
            entry.name == model
                && entry
                    .active_option()
                    .is_some_and(|route| route.api_method == api_method)
        })
        .unwrap_or_else(|| {
            panic!(
                "no `{model}` row via {api_method}: {:?}",
                picker
                    .filtered
                    .iter()
                    .map(|&i| picker.entries[i].name.clone())
                    .collect::<Vec<_>>()
            )
        });
    picker.selected = position;
    // Past the route column: Enter picks this exact route.
    picker.column = picker.max_navigable_column();
}

fn select_step_row(app: &mut App, name: &str) {
    let picker = app.inline_interactive_state.as_mut().expect("picker open");
    picker.selected = picker
        .filtered
        .iter()
        .position(|&i| picker.entries[i].name == name)
        .unwrap_or_else(|| panic!("no `{name}` level row"));
}

/// Enter on a model row, then Enter again if the row has a reasoning ladder
/// and the level step opened: selects the model at its preselected level.
fn enter_and_confirm_level(app: &mut App) {
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    if app
        .inline_interactive_state
        .as_ref()
        .is_some_and(|picker| picker.effort_step.is_some())
    {
        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
    }
}

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(code, KeyModifiers::empty()).unwrap();
}

#[test]
fn effort_step_model_list_has_one_row_per_model_and_route() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.open_model_picker();
    let picker = app.inline_interactive_state.as_ref().unwrap();

    for entry in &picker.entries {
        assert!(
            entry.effort.is_none() && !entry.name.ends_with(')'),
            "model rows carry no effort suffix: {:?}",
            entry.name
        );
    }
    let rows = |model: &str, api_method: &str| {
        picker
            .entries
            .iter()
            .filter(|entry| {
                entry.name == model
                    && entry
                        .active_option()
                        .is_some_and(|route| route.api_method == api_method)
            })
            .count()
    };
    assert_eq!(rows("gpt-5.5", "openai-oauth"), 1);
    assert_eq!(rows("claude-opus-4-8", "claude-oauth"), 1);
    assert_eq!(rows("claude-opus-4-8", "claude-api"), 1);
}

#[test]
fn effort_step_enter_on_effort_model_opens_levels_without_switching() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.open_model_picker();
    select_model_row(&mut app, "gpt-5.5", "openai-oauth");

    press(&mut app, KeyCode::Enter);

    assert!(app.pending_route_selection.is_none(), "no switch yet");
    assert!(app.pending_model_switch.is_none(), "no switch yet");
    assert_eq!(
        effort_step_names(&app),
        vec!["none", "minimal", "low", "med", "high", "xhigh", "max"],
        "the OpenAI ladder, without swarm modes"
    );
    let picker = app.inline_interactive_state.as_ref().unwrap();
    assert!(
        picker.entries.iter().all(|entry| entry.effort.is_some()),
        "every level row carries its effort"
    );
}

#[test]
fn effort_step_choosing_a_level_stages_model_and_effort_in_remote_mode() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
    app.open_model_picker();
    select_model_row(&mut app, "gpt-5.5", "openai-oauth");
    press(&mut app, KeyCode::Enter);
    select_step_row(&mut app, "max");

    press(&mut app, KeyCode::Enter);

    assert!(app.inline_interactive_state.is_none(), "picker closes");
    let route = app
        .pending_route_selection
        .as_ref()
        .expect("model switch staged");
    assert_eq!(route.model, "gpt-5.5");
    assert_eq!(route.api_method, "openai-oauth");
    assert_eq!(app.pending_reasoning_effort.as_deref(), Some("max"));
}

#[test]
fn effort_step_choosing_a_level_applies_model_and_effort_locally() {
    with_temp_jcode_home(|| {
        let provider = EffortRecordingProvider::default();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let shared: Arc<dyn Provider> = Arc::new(provider.clone());
        let registry = rt.block_on(crate::tool::Registry::new(shared.clone()));
        let mut app = App::new_for_test_harness(shared, registry);
        let mut picker = model_browser_state(false);
        picker.column = picker.max_navigable_column();
        app.inline_interactive_state = Some(picker);
        select_model_row(&mut app, "claude-opus-4-8", "claude-oauth");

        press(&mut app, KeyCode::Enter);
        assert!(provider.route.lock().unwrap().is_none(), "no switch yet");
        select_step_row(&mut app, "low");
        press(&mut app, KeyCode::Enter);

        assert!(app.inline_interactive_state.is_none());
        assert_eq!(
            provider.route.lock().unwrap().as_deref(),
            Some("claude-oauth:claude-opus-4-8")
        );
        assert_eq!(provider.effort.lock().unwrap().as_deref(), Some("low"));
    });
}

#[test]
fn effort_step_esc_returns_to_the_model_list_with_filter_kept() {
    let mut app = create_test_app();
    app.inline_interactive_state = Some(model_browser_state(false));
    type_into(&mut app, "opus");
    assert_eq!(selected_row_name(&app), "claude-opus-4-8");

    press(&mut app, KeyCode::Enter); // route column (two routes)
    press(&mut app, KeyCode::Enter); // method column
    press(&mut app, KeyCode::Enter); // level step
    assert!(
        effort_step_names(&app).contains(&"high".to_string()),
        "{:?}",
        effort_step_names(&app)
    );

    press(&mut app, KeyCode::Esc);

    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("Esc goes back, it does not close");
    assert_eq!(picker.filter, "opus");
    assert_eq!(picker.entries.len(), 4, "the full model list is back");
    assert_eq!(selected_row_name(&app), "claude-opus-4-8");
    assert_eq!(
        picker.column,
        picker.max_navigable_column(),
        "return keeps the parent navigation column"
    );
    assert_eq!(
        picker
            .selected_entry()
            .unwrap()
            .active_option()
            .unwrap()
            .api_method,
        "claude-oauth"
    );
    assert!(app.pending_route_selection.is_none());
}

#[test]
fn effort_step_route_without_ladder_switches_at_once() {
    let mut app = create_test_app();
    configure_test_remote_models_with_openai_recommendations(&mut app);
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
    select_model_row(&mut app, "claude-opus-4-8", "copilot");

    press(&mut app, KeyCode::Enter);

    assert!(app.inline_interactive_state.is_none(), "switched at once");
    assert!(app.pending_route_selection.is_some());
    assert!(app.pending_reasoning_effort.is_none());
}

#[test]
fn effort_step_preselects_current_effort_for_the_current_model() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        configure_test_remote_models_with_openai_recommendations(&mut app);
        app.remote_provider_name = Some("OpenAI".to_string());
        app.remote_reasoning_effort = Some("low".to_string());
        app.open_model_picker();
        select_model_row(&mut app, "gpt-5.2", "openai-oauth");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            selected_row_name(&app),
            "low",
            "current model keeps its level"
        );

        press(&mut app, KeyCode::Esc);
        select_model_row(&mut app, "claude-opus-4-8", "claude-oauth");
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            selected_row_name(&app),
            crate::config::Config::load()
                .provider
                .anthropic_reasoning_effort
                .as_deref()
                .unwrap_or("high"),
            "another family starts on its configured default"
        );

        // Another OpenAI model starts on the family's saved level.
        press(&mut app, KeyCode::Esc);
        crate::config::Config::set_openai_reasoning_effort(Some("xhigh")).unwrap();
        crate::config::invalidate_config_cache();
        select_model_row(&mut app, "gpt-5.5", "openai-oauth");
        press(&mut app, KeyCode::Enter);
        assert_eq!(selected_row_name(&app), "xhigh", "saved default level");
    });
}

#[path = "model_effort_step/effort_preferences.rs"]
mod effort_preferences;
