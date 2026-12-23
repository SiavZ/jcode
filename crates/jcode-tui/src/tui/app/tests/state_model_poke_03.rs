// Purpose: Apply enterprise metadata and exercise API key activation with a configurable provider and environment guard.
// Invariants: Avoid catalog work on ordinary startup or remote picker open and surface authenticated model changes without opening a picker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/model_context_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_effort_step.rs
// ├── crates/jcode-tui/src/tui/app/tests/model_picker_startup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/overnight_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/prompt_history_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/session_commands_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03_turn_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
include!("model_picker_startup_tests.rs");

fn create_enterprise_metadata_test_app() -> App {
    let mut app = create_test_app();
    app.is_remote = true;
    let metadata = jcode_provider_core::ModelMetadata {
        context_window: Some(328_000),
        max_input_tokens: Some(200_000),
        reasoning_efforts: vec![
            "low".into(),
            "medium".into(),
            "high".into(),
            "xhigh".into(),
            "max".into(),
        ],
        ..jcode_provider_core::ModelMetadata::default()
    };
    let route = crate::provider::ModelRoute {
        model: "claude-sonnet-5.5".into(),
        provider: "Copilot".into(),
        api_method: "copilot".into(),
        available: true,
        detail: String::new(),
        catalog_metadata: Some(metadata),
        usage: None,
        cheapness: None,
    };
    app.replace_remote_model_catalog_snapshot(jcode_provider_core::ModelCatalogSnapshot::new(
        Some("Copilot".into()),
        Some("claude-sonnet-5.5".into()),
        vec!["claude-sonnet-5.5".into()],
        vec![route],
    ));
    app
}

#[test]
fn should_display_enterprise_context_from_remote_catalog() {
    with_temp_jcode_home(|| {
        let app = create_enterprise_metadata_test_app();
        assert_eq!(app.context_limit, 328_000);
    });
}

#[test]
fn should_use_enterprise_prompt_budget_in_remote_compaction() {
    with_temp_jcode_home(|| {
        let app = create_enterprise_metadata_test_app();
        let compaction = app.registry.compaction();
        assert_eq!(compaction.try_read().unwrap().token_budget(), 200_000);
    });
}

#[test]
fn should_show_exact_enterprise_efforts_in_remote_picker() {
    with_temp_jcode_home(|| {
        let mut app = create_enterprise_metadata_test_app();
        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        // Enter on the model opens the level step with the catalog's levels.
        select_model_row(&mut app, "claude-sonnet-5.5", "copilot");
        press(&mut app, KeyCode::Enter);
        let efforts: std::collections::BTreeSet<&str> = app
            .inline_interactive_state
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .filter_map(|entry| entry.effort.as_deref())
            .collect();
        assert_eq!(
            efforts,
            std::collections::BTreeSet::from(["low", "medium", "high", "xhigh", "max"])
        );
    });
}

#[test]
fn test_remote_model_command_opens_picker_without_catalog_request() {
    let mut app = create_test_app();
    configure_test_remote_models(&mut app);
    app.input = "/model".to_string();
    app.cursor_pos = app.input.len();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let request_id_before = remote.next_request_id_for_test();

    rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
        .unwrap();

    assert!(app.inline_interactive_state.is_some());
    assert_eq!(
        remote.next_request_id_for_test(),
        request_id_before,
        "opening /model must not refresh or request a remote catalog"
    );
}

#[derive(Clone)]
struct AuthUxStateSpaceProvider {
    authed: StdArc<AtomicBool>,
    refreshes: StdArc<AtomicUsize>,
    model: StdArc<StdMutex<String>>,
    set_model_requests: StdArc<StdMutex<Vec<String>>>,
    provider_id: &'static str,
    provider_label: &'static str,
    models: &'static [&'static str],
    include_wrong_profile_first: bool,
    include_generic_profile_duplicate: bool,
}

impl AuthUxStateSpaceProvider {
    fn routes(&self) -> Vec<crate::provider::ModelRoute> {
        let authed = self.authed.load(Ordering::SeqCst);
        let mut routes = Vec::new();
        if self.include_wrong_profile_first {
            routes.push(crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "wrong-profile-first".to_string(),
                provider: self.provider_label.to_string(),
                api_method: "openai-compatible:other-provider".to_string(),
                available: authed,
                detail: if authed {
                    "fresh wrong-profile catalog route".to_string()
                } else {
                    "no API key".to_string()
                },
                usage: None,
                cheapness: None,
            });
        }
        for model in self.models {
            routes.push(crate::provider::ModelRoute {
                catalog_metadata: None,
                model: (*model).to_string(),
                provider: self.provider_label.to_string(),
                api_method: format!("openai-compatible:{}", self.provider_id),
                available: authed,
                detail: if authed {
                    "fresh catalog route".to_string()
                } else {
                    "no API key".to_string()
                },
                usage: None,
                cheapness: None,
            });
            if self.include_generic_profile_duplicate {
                routes.push(crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: (*model).to_string(),
                    provider: self.provider_label.to_string(),
                    api_method: "openai-compatible".to_string(),
                    available: authed,
                    detail: if authed {
                        "duplicate generic direct route".to_string()
                    } else {
                        "no API key".to_string()
                    },
                    usage: None,
                    cheapness: None,
                });
            }
        }
        routes
    }
}

#[async_trait::async_trait]
impl Provider for AuthUxStateSpaceProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("AuthUxStateSpaceProvider")
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn available_models_display(&self) -> Vec<String> {
        self.routes()
            .into_iter()
            .filter(|route| route.available)
            .map(|route| route.model)
            .collect()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        self.routes()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.set_model_requests
            .lock()
            .unwrap()
            .push(model.to_string());
        let model = model
            .strip_prefix(&format!("{}:", self.provider_id))
            .unwrap_or(model);
        let found = self
            .routes()
            .into_iter()
            .any(|route| route.available && route.model == model);
        if !found {
            anyhow::bail!("model {model} is not available in the refreshed catalog");
        }
        *self.model.lock().unwrap() = model.to_string();
        Ok(())
    }

    fn on_auth_changed(&self) {
        self.authed.store(true, Ordering::SeqCst);
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(crate::provider::ModelCatalogRefreshSummary {
            model_count_before: 0,
            model_count_after: 2,
            models_added: 2,
            models_removed: 0,
            models_added_names: Vec::new(),
            models_removed_names: Vec::new(),
            route_count_before: 0,
            route_count_after: 2,
            routes_added: 2,
            routes_removed: 0,
            routes_changed: 0,
        })
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_new_local_session_does_not_run_post_login_model_refresh() {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();

    let authed = StdArc::new(AtomicBool::new(false));
    let refreshes = StdArc::new(AtomicUsize::new(0));
    let provider: Arc<dyn Provider> = Arc::new(AuthUxStateSpaceProvider {
        authed: StdArc::clone(&authed),
        refreshes: StdArc::clone(&refreshes),
        model: StdArc::new(StdMutex::new("existing-model".to_string())),
        set_model_requests: StdArc::new(StdMutex::new(Vec::new())),
        provider_id: "state-space",
        provider_label: "StateSpace",
        models: &["state-space-alpha", "state-space-beta"],
        include_wrong_profile_first: false,
        include_generic_profile_duplicate: false,
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let _guard = rt.enter();
    let app = App::new_for_test_harness(provider, registry);

    // Give any accidentally spawned startup work a chance to execute.
    std::thread::sleep(Duration::from_millis(50));

    assert!(
        !authed.load(Ordering::SeqCst),
        "startup called on_auth_changed"
    );
    assert_eq!(
        refreshes.load(Ordering::SeqCst),
        0,
        "startup refreshed a provider catalog"
    );
    assert!(!app.auth_catalog_refresh_pending);
    assert!(
        !app.onboarding_auto_model_selection_active
            .load(Ordering::SeqCst)
    );
    assert!(
        app.onboarding_auto_model_selection_baseline
            .lock()
            .unwrap()
            .is_none()
    );
}

#[test]
fn test_tui_api_key_auth_refreshes_catalog_shows_diff_without_opening_picker() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let provider = AuthUxStateSpaceProvider {
            authed: StdArc::new(AtomicBool::new(false)),
            refreshes: StdArc::new(AtomicUsize::new(0)),
            model: StdArc::new(StdMutex::new("pre-auth-model".to_string())),
            set_model_requests: StdArc::new(StdMutex::new(Vec::new())),
            provider_id: "state-space",
            provider_label: "StateSpace",
            models: &["state-space-alpha", "state-space-beta"],
            include_wrong_profile_first: true,
            include_generic_profile_duplicate: false,
        };
        let refreshes = provider.refreshes.clone();
        let provider: Arc<dyn Provider> = Arc::new(provider);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        let mut bus_rx = crate::bus::Bus::global().subscribe();
        while bus_rx.try_recv().is_ok() {}

        let _guard = rt.enter();
        app.start_openai_compatible_post_login_activation(
            "state-space".to_string(),
            "StateSpace".to_string(),
        );
        assert_eq!(
            app.status_notice(),
            Some("StateSpace: fetching models...".to_string())
        );
        assert!(
            app.inline_interactive_state.is_none(),
            "auth-triggered discovery should not open /model automatically"
        );

        // The bus is process-global: only this app's activation counts.
        let own_session = app.session.id.clone();
        let activation = rt.block_on(async {
            loop {
                match tokio::time::timeout(Duration::from_secs(2), bus_rx.recv()).await {
                    Ok(Ok(event @ crate::bus::BusEvent::ProviderModelActivated { .. }))
                        if matches!(&event, crate::bus::BusEvent::ProviderModelActivated { session_id, .. } if *session_id == own_session) =>
                    {
                        break event;
                    }
                    Ok(Ok(_)) => continue,
                    other => panic!("expected ProviderModelActivated event, got {other:?}"),
                }
            }
        });
        assert_eq!(
            refreshes.load(Ordering::SeqCst),
            1,
            "auth completion must refresh the model catalog exactly once"
        );

        super::local::handle_bus_event(&mut app, Ok(activation));
        assert!(
            app.inline_interactive_state.is_none(),
            "activation completion should still not open /model automatically"
        );
        assert_eq!(app.session.model.as_deref(), Some("state-space-alpha"));
        let last = app.display_messages.last().expect("activation message");
        assert!(last.content.contains("Added models:"));
        assert!(last.content.contains("state-space-alpha"));
        assert!(last.content.contains("state-space-beta"));
        assert!(last.content.contains("Use /model"));
        assert!(!last.content.contains("model picker is open"));

        assert!(super::model_context::handle_model_command(
            &mut app,
            "/model state-space-beta"
        ));
        assert_eq!(app.session.model.as_deref(), Some("state-space-beta"));
        assert_eq!(
            app.status_notice(),
            Some("Model → state-space-beta".to_string())
        );
    });
}

struct AzureLoginEnvGuard {
    saved: Vec<(&'static str, Option<String>)>,
}

impl AzureLoginEnvGuard {
    fn save(keys: &[&'static str]) -> Self {
        let saved = keys
            .iter()
            .map(|key| (*key, jcode_env::var(key).ok()))
            .collect();
        for key in keys {
            crate::env::remove_var(key);
        }
        Self { saved }
    }
}

impl Drop for AzureLoginEnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

include!("overnight_commands.rs");

#[path = "state_model_poke_03/prompt_history_keys.rs"]
mod prompt_history_keys;

#[path = "state_model_poke_03_additional_tests.rs"]
mod additional_test_open_work_rearms_auto_poke_after_completion_gate_breaker;

#[path = "state_model_poke_03_turn_completion.rs"]
mod turn_completion;

#[path = "state_model_poke_03/catalog_cache.rs"]
mod catalog_cache;
#[path = "state_model_poke_03/catalog_failures.rs"]
mod catalog_failures;
#[path = "state_model_poke_03/cerebras_login.rs"]
mod cerebras_login;
#[path = "state_model_poke_03/login_activation.rs"]
mod login_activation;
#[path = "state_model_poke_03/login_preview.rs"]
mod login_preview;
#[path = "state_model_poke_03/model_routes_ui.rs"]
mod model_routes_ui;
#[path = "state_model_poke_03/provider_labels.rs"]
mod provider_labels;
#[path = "state_model_poke_03/session_commands_ui.rs"]
mod session_commands_ui;
#[path = "state_model_poke_03/todo_confidence.rs"]
mod todo_confidence;
