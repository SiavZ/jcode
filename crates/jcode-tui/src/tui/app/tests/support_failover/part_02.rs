// Purpose: Seed account pools and build switchable, service-tier, Gemini and auth-refresh test providers.
// Invariants: Share switch and refresh state across provider forks and invalidate cached configuration after writing test settings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/out_of_credit_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/credential_fallback.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/usage_limit_failover.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01_runtime_mode_status.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/final_response_followup.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/completion_gates.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/ownership_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_offers.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/fallback_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes/route_confirmation.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_reload_followup_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/todo_confidence.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/out_of_credit_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/failover_prompt.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
#[path = "out_of_credit_tests.rs"]
mod out_of_credit;

#[derive(Clone)]
struct FastMockProvider {
    service_tier: StdArc<StdMutex<Option<String>>>,
}

#[async_trait::async_trait]
impl Provider for FastMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("FastMockProvider")
    }

    fn name(&self) -> &str {
        "mock"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn service_tier(&self) -> Option<String> {
        self.service_tier.lock().unwrap().clone()
    }

    fn set_service_tier(&self, service_tier: &str) -> anyhow::Result<()> {
        let normalized = match service_tier.trim().to_ascii_lowercase().as_str() {
            "priority" | "fast" => Some("priority".to_string()),
            "off" | "default" | "auto" | "none" => None,
            other => anyhow::bail!("unsupported service tier {other}"),
        };
        *self.service_tier.lock().unwrap() = normalized;
        Ok(())
    }
}

#[derive(Clone)]
struct SwitchableMockProvider {
    active_provider: StdArc<StdMutex<String>>,
}

#[async_trait::async_trait]
impl Provider for SwitchableMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("SwitchableMockProvider")
    }

    fn name(&self) -> &str {
        if self.active_provider.lock().unwrap().as_str() == "openai" {
            "OpenAI"
        } else {
            "Claude"
        }
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(
            if self.active_provider.lock().unwrap().as_str() == "openai" {
                jcode_provider_core::ResolvedCredential::Oauth
            } else {
                jcode_provider_core::ResolvedCredential::ApiKey
            },
        )
    }

    fn oauth_account_label(&self) -> Option<String> {
        (self.active_provider.lock().unwrap().as_str() == "openai")
            .then(|| "openai-otter".to_string())
    }

    fn model(&self) -> String {
        match self.active_provider.lock().unwrap().as_str() {
            "openai" => "gpt-5.4".to_string(),
            _ => "claude-test".to_string(),
        }
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn set_model(&self, route: &str) -> Result<()> {
        anyhow::ensure!(
            route == "openai-oauth@openai-fox:gpt-5.4",
            "unexpected route: {route}"
        );
        *self.active_provider.lock().unwrap() = "openai".to_string();
        Ok(())
    }

    fn switch_active_provider_to(&self, _provider: &str) -> Result<()> {
        anyhow::bail!("generic provider failover is not account-safe")
    }
}

fn seed_failover_openai_accounts() {
    for label in ["openai-otter", "openai-fox"] {
        let refresh = format!("tui-failover-fixture-refresh-{label}");
        let saved = crate::auth::codex::upsert_account_from_tokens(
            label,
            "fake-access",
            &refresh,
            None,
            None,
        )
        .expect("save countdown fixture login");
        assert_eq!(saved, label);
        crate::provider::populate_account_models_for_scope(
            label,
            vec!["gpt-5.4".into(), "gpt-5.2".into()],
        );
        crate::provider::clear_openai_provider_unavailability_for_account_label(Some(label));
    }
    crate::provider::clear_openai_provider_unavailability_for_account_label(Some("openai-fox"));
}

fn create_switchable_test_app(initial_provider: &str) -> (App, StdArc<StdMutex<String>>) {
    ensure_test_jcode_home_if_unset();
    seed_failover_openai_accounts();
    // The Claude test source is explicitly enrolled as a metered API route.
    let mut pool = crate::auth::account_pool::AccountPool::load();
    pool.members.push("anthropic-api".into());
    pool.save().unwrap();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let active_provider = StdArc::new(StdMutex::new(initial_provider.to_string()));
    let provider: Arc<dyn Provider> = Arc::new(SwitchableMockProvider {
        active_provider: active_provider.clone(),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    (app, active_provider)
}

#[derive(Clone)]
struct AuthRefreshingMockProvider {
    logged_in: StdArc<StdMutex<bool>>,
}

#[async_trait::async_trait]
impl Provider for AuthRefreshingMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("AuthRefreshingMockProvider")
    }

    fn name(&self) -> &str {
        "auth-refresh-mock"
    }

    fn model(&self) -> String {
        if *self.logged_in.lock().unwrap() {
            "claude-opus-4.6".to_string()
        } else {
            "gpt-5.4".to_string()
        }
    }

    fn available_models_display(&self) -> Vec<String> {
        if *self.logged_in.lock().unwrap() {
            vec![
                "claude-opus-4.6".to_string(),
                "grok-code-fast-1".to_string(),
            ]
        } else {
            vec!["gpt-5.4".to_string()]
        }
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        if *self.logged_in.lock().unwrap() {
            vec![
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "claude-opus-4.6".to_string(),
                    provider: "Copilot".to_string(),
                    api_method: "copilot".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                },
                crate::provider::ModelRoute {
                    catalog_metadata: None,
                    model: "grok-code-fast-1".to_string(),
                    provider: "Copilot".to_string(),
                    api_method: "copilot".to_string(),
                    available: true,
                    detail: String::new(),
                    usage: None,
                    cheapness: None,
                },
            ]
        } else {
            vec![crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.4".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            }]
        }
    }

    fn on_auth_changed(&self) {
        *self.logged_in.lock().unwrap() = true;
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[derive(Clone)]
struct AsyncAuthRefreshingMockProvider {
    started: StdArc<AtomicBool>,
    completed: StdArc<AtomicBool>,
    delay: Duration,
}

#[async_trait::async_trait]
impl Provider for AsyncAuthRefreshingMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("AsyncAuthRefreshingMockProvider")
    }

    fn name(&self) -> &str {
        "async-auth-refresh-mock"
    }

    fn on_auth_changed(&self) {
        self.started.store(true, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        self.completed.store(true, Ordering::SeqCst);
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn create_auth_refresh_test_app() -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(AuthRefreshingMockProvider {
        logged_in: StdArc::new(StdMutex::new(false)),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

fn write_test_config(contents: &str) {
    let path = crate::config::Config::path().expect("config path");
    std::fs::create_dir_all(path.parent().expect("config dir")).expect("config dir");
    std::fs::write(path, contents).expect("write config");
    crate::config::invalidate_config_cache();
}

fn failover_error_message(prompt: &crate::provider::ProviderFailoverPrompt) -> String {
    format!(
        "[jcode-provider-failover]{}\nignored",
        serde_json::to_string(prompt).expect("serialize failover prompt")
    )
}

fn create_fast_test_app() -> App {
    let provider: Arc<dyn Provider> = Arc::new(FastMockProvider {
        service_tier: StdArc::new(StdMutex::new(None)),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

fn create_gemini_test_app() -> App {
    create_gemini_test_app_with_credential(jcode_provider_core::ResolvedCredential::Oauth)
}

fn create_gemini_test_app_with_credential(
    credential: jcode_provider_core::ResolvedCredential,
) -> App {
    struct GeminiMockProvider(jcode_provider_core::ResolvedCredential);

    #[async_trait::async_trait]
    impl Provider for GeminiMockProvider {
        async fn complete(
            &self,
            _messages: &[Message],
            _tools: &[crate::message::ToolDefinition],
            _system: &str,
            _resume_session_id: Option<&str>,
        ) -> Result<crate::provider::EventStream> {
            unimplemented!("Mock provider")
        }

        fn name(&self) -> &str {
            "gemini"
        }

        fn model(&self) -> String {
            "gemini-2.5-pro".to_string()
        }

        fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
            Some(self.0)
        }

        fn fork(&self) -> Arc<dyn Provider> {
            Arc::new(GeminiMockProvider(self.0))
        }
    }

    let provider: Arc<dyn Provider> = Arc::new(GeminiMockProvider(credential));
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

#[path = "part_02/failover_recovery.rs"]
mod failover_recovery;
#[path = "part_02/picker_providers.rs"]
mod picker_providers;
use picker_providers::{
    create_antigravity_picker_test_app, create_failing_model_switch_test_app,
    create_login_smoke_model_app,
};
#[path = "part_02/credential_fallback.rs"]
mod credential_fallback;
#[path = "part_02/usage_limit_failover.rs"]
mod usage_limit_failover;
