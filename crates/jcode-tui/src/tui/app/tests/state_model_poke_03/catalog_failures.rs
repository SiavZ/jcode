// Purpose: Simulate empty and failed compatible catalogs and a rejected model switch.
// Invariants: Avoid activating a profile default without routes and keep failures actionable in the picker.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/auth/compatible_activation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct EmptyPostLoginCatalogProvider {
    refreshes: StdArc<AtomicUsize>,
    set_model_attempts: StdArc<AtomicUsize>,
}

#[derive(Clone)]
struct FailingPostLoginCatalogProvider {
    refreshes: StdArc<AtomicUsize>,
    set_model_attempts: StdArc<AtomicUsize>,
}

#[async_trait::async_trait]
impl Provider for EmptyPostLoginCatalogProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("EmptyPostLoginCatalogProvider")
    }

    fn name(&self) -> &str {
        "empty-catalog"
    }

    fn model(&self) -> String {
        "pre-auth-model".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![]
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.set_model_attempts.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected attempt to switch to {model}")
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(crate::provider::ModelCatalogRefreshSummary {
            model_count_before: 0,
            model_count_after: 0,
            models_added: 0,
            models_removed: 0,
            models_added_names: Vec::new(),
            models_removed_names: Vec::new(),
            route_count_before: 0,
            route_count_after: 0,
            routes_added: 0,
            routes_removed: 0,
            routes_changed: 0,
        })
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[async_trait::async_trait]
impl Provider for FailingPostLoginCatalogProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("FailingPostLoginCatalogProvider")
    }

    fn name(&self) -> &str {
        "failing-catalog"
    }

    fn model(&self) -> String {
        "pre-auth-model".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![]
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.set_model_attempts.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected attempt to switch to {model}")
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("fixture refresh failed before server auth-change catalog refresh")
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_tui_openai_compatible_empty_catalog_does_not_switch_to_profile_default() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let refreshes = StdArc::new(AtomicUsize::new(0));
        let set_model_attempts = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(EmptyPostLoginCatalogProvider {
            refreshes: StdArc::clone(&refreshes),
            set_model_attempts: StdArc::clone(&set_model_attempts),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        let mut bus_rx = crate::bus::Bus::global().subscribe();
        while bus_rx.try_recv().is_ok() {}

        let _guard = rt.enter();
        app.start_openai_compatible_post_login_activation(
            "cerebras".to_string(),
            "Cerebras".to_string(),
        );

        // The bus is process-global: ignore other tests' sessions and logins.
        let own_session = app.session.id.clone();
        let activity = rt.block_on(async {
            loop {
                match tokio::time::timeout(Duration::from_secs(2), bus_rx.recv()).await {
                    Ok(Ok(crate::bus::BusEvent::ProviderModelActivated { session_id, .. }))
                        if session_id == own_session =>
                    {
                        panic!("empty catalog must not activate a provider model")
                    }
                    Ok(Ok(crate::bus::BusEvent::LoginCompleted(login)))
                        if login.provider == "Cerebras" =>
                    {
                        panic!(
                            "empty local catalog must not publish final login failure: {login:?}"
                        )
                    }
                    Ok(Ok(crate::bus::BusEvent::UiActivity(activity)))
                        if activity.session_id.as_deref() == Some(own_session.as_str())
                            && activity.message.contains("Model Discovery Still Updating") =>
                    {
                        break activity;
                    }
                    Ok(Ok(_)) => continue,
                    other => panic!("expected pending catalog activity, got {other:?}"),
                }
            }
        });

        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(
            set_model_attempts.load(Ordering::SeqCst),
            0,
            "post-login activation must not try the metadata default when the catalog has no selectable route"
        );
        assert!(activity.message.contains("Saved credentials are active"));
        assert!(activity.message.contains("Jcode is still processing"));
        assert!(!activity.message.contains("did not switch models"));
        assert!(!activity.message.contains("documented default"));
        assert!(!activity.message.contains("qwen-3-coder-480b"));
    });
}

#[test]
fn test_tui_openai_compatible_local_refresh_failure_is_pending_not_final_failure() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let refreshes = StdArc::new(AtomicUsize::new(0));
        let set_model_attempts = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(FailingPostLoginCatalogProvider {
            refreshes: StdArc::clone(&refreshes),
            set_model_attempts: StdArc::clone(&set_model_attempts),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        let mut bus_rx = crate::bus::Bus::global().subscribe();
        while bus_rx.try_recv().is_ok() {}

        let _guard = rt.enter();
        app.start_openai_compatible_post_login_activation(
            "cerebras".to_string(),
            "Cerebras".to_string(),
        );

        // The bus is process-global: ignore other tests' sessions and logins.
        let own_session = app.session.id.clone();
        let activity = rt.block_on(async {
            loop {
                match tokio::time::timeout(Duration::from_secs(2), bus_rx.recv()).await {
                    Ok(Ok(crate::bus::BusEvent::ProviderModelActivated { session_id, .. }))
                        if session_id == own_session =>
                    {
                        panic!("failing local refresh must not activate a provider model")
                    }
                    Ok(Ok(crate::bus::BusEvent::LoginCompleted(login)))
                        if login.provider == "Cerebras" =>
                    {
                        panic!(
                            "local refresh failure must not publish a final login failure while server auth-change recovery can still finish: {login:?}"
                        )
                    }
                    Ok(Ok(crate::bus::BusEvent::UiActivity(activity)))
                        if activity.session_id.as_deref() == Some(own_session.as_str())
                            && activity.message.contains("Model Discovery Still Updating") =>
                    {
                        break activity;
                    }
                    Ok(Ok(_)) => continue,
                    other => panic!("expected pending catalog activity, got {other:?}"),
                }
            }
        });

        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(
            set_model_attempts.load(Ordering::SeqCst),
            0,
            "local refresh failure must not try to switch models from an unavailable catalog"
        );
        assert!(activity.message.contains("Saved credentials are active"));
        assert!(
            activity
                .message
                .contains("server auth-change catalog refresh")
        );
        assert!(activity.message.contains("fixture refresh failed"));
        assert!(!activity.message.contains("Login: failed"));
        assert!(!activity.message.contains("Unable to sign in"));
        assert!(!activity.message.contains("did not switch models"));
    });
}

#[test]
fn test_local_model_picker_selection_failure_keeps_picker_open_and_shows_next_steps() {
    with_temp_jcode_home(|| {
        let mut app = create_failing_model_switch_test_app();

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert!(app.inline_interactive_state.is_some());

        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .expect("enter should be handled");

        assert!(
            app.inline_interactive_state.is_some(),
            "picker should remain open so the user can choose another model"
        );
        assert_eq!(app.status_notice(), Some("Model switch failed".to_string()));

        let last = app.display_messages.last().expect("display message");
        assert_eq!(last.role, "error");
        assert!(last.content.contains("credentials expired"));
        assert!(last.content.contains("/model"));
        assert!(last.content.contains("/login"));
        assert!(last.content.contains("/accounts"));
    });
}
