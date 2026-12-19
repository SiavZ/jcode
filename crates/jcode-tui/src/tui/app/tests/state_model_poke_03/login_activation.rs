// Purpose: Drive delayed authentication refresh and an Azure model switch with local provider doubles.
// Invariants: Wait for catalog activation and switch models without sending a completion request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/stream.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_login_completed_spawns_auth_refresh_when_runtime_is_available() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let started = StdArc::new(AtomicBool::new(false));
        let completed = StdArc::new(AtomicBool::new(false));
        let provider: Arc<dyn Provider> = Arc::new(AsyncAuthRefreshingMockProvider {
            started: StdArc::clone(&started),
            completed: StdArc::clone(&completed),
            delay: Duration::from_millis(150),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        let _guard = rt.enter();
        let start = Instant::now();
        app.handle_login_completed(crate::bus::LoginCompleted {
            provider: "openrouter".to_string(),
            success: true,
            message: "OpenRouter ready".to_string(),
        });
        let elapsed = start.elapsed();

        assert!(
            elapsed < Duration::from_millis(100),
            "login completion should not block on auth refresh, took {:?}",
            elapsed
        );

        let wait_start = Instant::now();
        while !started.load(Ordering::SeqCst) || !completed.load(Ordering::SeqCst) {
            assert!(
                wait_start.elapsed() < Duration::from_secs(2),
                "background auth refresh did not complete"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    });
}

#[test]
fn test_model_picker_waits_for_async_post_login_catalog_activation() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let logged_in = StdArc::new(StdMutex::new(false));
        let provider: Arc<dyn Provider> = Arc::new(AuthRefreshingMockProvider {
            logged_in: StdArc::clone(&logged_in),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        let mut bus_rx = crate::bus::Bus::global().subscribe();

        {
            let _guard = rt.enter();
            app.handle_login_completed(crate::bus::LoginCompleted {
                provider: "auto-import".to_string(),
                success: true,
                message: "Imported existing logins".to_string(),
            });
            app.open_model_picker();
        }

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("loading model picker should be open");
        assert_eq!(picker.entries.len(), 1);
        assert!(
            picker.entries[0].options[0]
                .detail
                .contains("updating model list")
        );
        // The single loading row labels the *current* model (which may legitimately
        // still be the pre-import one until async activation lands), so check the
        // route metadata: the stale pre-import catalog route must not be shown as a
        // selectable ready entry.
        assert!(
            !picker
                .entries
                .iter()
                .flat_map(|entry| entry.options.iter())
                .any(|option| option.api_method == "openai-oauth"),
            "the stale pre-import catalog must not be presented as ready"
        );

        let ready = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let event = bus_rx.recv().await.expect("auth catalog event");
                    if matches!(event, crate::bus::BusEvent::AuthCatalogRefreshReady) {
                        break event;
                    }
                }
            })
            .await
            .expect("post-login activation should finish")
        });
        assert!(crate::tui::app::local::handle_bus_event(
            &mut app,
            Ok(ready)
        ));
        assert!(*logged_in.lock().unwrap());
        wait_for_model_picker_load(&mut app);

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should refresh in place");
        assert!(
            picker
                .entries
                .iter()
                .any(|entry| entry.name == "claude-opus-4.6")
        );
        assert!(
            picker
                .entries
                .iter()
                .any(|entry| entry.name == "grok-code-fast-1")
        );
    });
}

#[test]
fn test_login_completed_surfaces_new_provider_models_in_local_model_picker() {
    with_temp_jcode_home(|| {
        let mut app = create_auth_refresh_test_app();

        app.handle_prepared_login_completed(crate::bus::LoginCompleted {
            provider: "copilot".to_string(),
            success: true,
            message: "Authenticated as **octocat** via GitHub Copilot.\n\nCopilot models are now available in `/model`."
                .to_string(),
        });

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("model picker should be open");

        let copilot_entry = picker
            .entries
            .iter()
            .find(|entry| entry.name == "claude-opus-4.6")
            .expect("copilot model should be shown after login");

        assert!(
            picker
                .entries
                .iter()
                .any(|entry| entry.name == "grok-code-fast-1"),
            "all newly available Copilot models should appear in /model"
        );
        assert!(copilot_entry.options.iter().any(|route| {
            route.provider == "Copilot" && route.api_method == "copilot" && route.available
        }));

        assert!(
            picker.entries[0]
                .options
                .iter()
                .any(|route| route.provider == "Copilot" && route.detail.contains("recently added")),
            "recently authenticated provider should be prioritized and marked in /model"
        );
    });
}

#[derive(Clone)]
struct AzureLoginMockProvider {
    model: StdArc<StdMutex<String>>,
    auth_changed: StdArc<AtomicUsize>,
    complete_calls: StdArc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for AzureLoginMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        self.complete_calls.fetch_add(1, Ordering::SeqCst);
        let stream = futures::stream::empty::<Result<crate::message::StreamEvent>>();
        Ok(Box::pin(stream) as crate::provider::EventStream)
    }

    fn name(&self) -> &str {
        "OpenRouter"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let model = model
            .trim()
            .strip_prefix("openrouter:")
            .unwrap_or_else(|| model.trim())
            .trim();
        if model.is_empty() {
            anyhow::bail!("model cannot be empty");
        }
        *self.model.lock().unwrap() = model.to_string();
        Ok(())
    }

    fn available_models_display(&self) -> Vec<String> {
        vec![self.model()]
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: self.model(),
            provider: "Azure OpenAI".to_string(),
            api_method: "openai-compatible".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        }]
    }

    fn on_auth_changed(&self) {
        self.auth_changed.fetch_add(1, Ordering::SeqCst);
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_azure_login_completion_switches_local_model_without_completion() {
    let _env_lock = crate::storage::lock_test_env();
    let _guard = AzureLoginEnvGuard::save(&[
        "AZURE_OPENAI_ENDPOINT",
        "AZURE_OPENAI_MODEL",
        "AZURE_OPENAI_API_KEY",
        "AZURE_OPENAI_USE_ENTRA",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);
    crate::env::set_var("AZURE_OPENAI_ENDPOINT", "https://example.openai.azure.com");
    crate::env::set_var("AZURE_OPENAI_MODEL", "azure-deployment");
    crate::env::set_var("AZURE_OPENAI_API_KEY", "test-key");
    crate::env::set_var("AZURE_OPENAI_USE_ENTRA", "0");

    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let model = StdArc::new(StdMutex::new("old-model".to_string()));
    let auth_changed = StdArc::new(AtomicUsize::new(0));
    let complete_calls = StdArc::new(AtomicUsize::new(0));
    let provider: Arc<dyn Provider> = Arc::new(AzureLoginMockProvider {
        model: StdArc::clone(&model),
        auth_changed: StdArc::clone(&auth_changed),
        complete_calls: StdArc::clone(&complete_calls),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    // This test asserts the login-completed status notice; a brand-new-install
    // classification would let first-run onboarding overwrite it with the
    // StartChoice prompt. Pre-commit the onboarding guard so the flow never
    // starts.
    app.onboarding_startup_checked = true;
    app.onboarding_flow = Some(crate::tui::app::onboarding_flow::OnboardingFlow {
        phase: crate::tui::app::onboarding_flow::OnboardingPhase::Done,
    });
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app.provider_session_id = Some("stale-upstream".to_string());
    app.session.provider_session_id = Some("stale-upstream".to_string());
    app.session.model = Some("old-model".to_string());

    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "Azure OpenAI".to_string(),
        success: true,
        message: "Azure OpenAI ready".to_string(),
    });

    assert_eq!(&*model.lock().unwrap(), "azure-deployment");
    assert_eq!(app.session.model.as_deref(), Some("azure-deployment"));
    assert_eq!(app.provider_session_id, None);
    assert_eq!(app.session.provider_session_id, None);
    assert_eq!(auth_changed.load(Ordering::SeqCst), 1);
    assert_eq!(complete_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        jcode_env::var("JCODE_RUNTIME_PROVIDER").as_deref(),
        Ok("azure-openai")
    );
    assert_eq!(
        app.status_notice(),
        Some("Login: Azure OpenAI ready (azure-deployment)".to_string())
    );
}
