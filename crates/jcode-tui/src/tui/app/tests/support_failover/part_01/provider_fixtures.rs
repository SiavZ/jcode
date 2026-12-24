// Purpose: Construct named, refresh-summary and route-recording providers and wait for picker loading.
// Invariants: Keep provider calls local, capture exact requested specs and bound polling time.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/route_load.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/token_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_02/model_completion.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_activation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

#[derive(Clone)]
struct NamedMockProvider {
    name: &'static str,
    model: &'static str,
}

#[derive(Clone)]
struct RefreshSummaryProvider {
    summary: crate::provider::ModelCatalogRefreshSummary,
}

#[derive(Clone)]
struct OpenRouterSpecCaptureProvider {
    set_model_calls: StdArc<StdMutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl Provider for NamedMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("NamedMockProvider")
    }

    fn name(&self) -> &str {
        self.name
    }

    fn model(&self) -> String {
        self.model.to_string()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[async_trait::async_trait]
impl Provider for RefreshSummaryProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("RefreshSummaryProvider")
    }

    fn name(&self) -> &str {
        "refresh-summary"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    async fn refresh_model_catalog(&self) -> Result<crate::provider::ModelCatalogRefreshSummary> {
        Ok(self.summary.clone())
    }
}

#[async_trait::async_trait]
impl Provider for OpenRouterSpecCaptureProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("OpenRouterSpecCaptureProvider")
    }

    fn name(&self) -> &str {
        "openrouter-spec-capture"
    }

    fn model(&self) -> String {
        "gpt-5.4".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "gpt-5.4".to_string(),
            provider: "OpenAI".to_string(),
            api_method: "openrouter".to_string(),
            available: true,
            detail: "cached route".to_string(),
            usage: None,
            cheapness: None,
        }]
    }

    fn available_providers_for_model(&self, model: &str) -> Vec<String> {
        if model == "gpt-5.4" || model == "openai/gpt-5.4" {
            vec!["auto".to_string(), "OpenAI".to_string()]
        } else {
            Vec::new()
        }
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        vec!["high"]
    }

    fn reasoning_effort(&self) -> Option<String> {
        Some("high".to_string())
    }

    fn set_reasoning_effort(&self, _effort: &str) -> Result<()> {
        Ok(())
    }

    fn set_model(&self, model: &str) -> Result<()> {
        self.set_model_calls.lock().unwrap().push(model.to_string());
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

pub(super) fn create_named_provider_test_app(name: &'static str, model: &'static str) -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(NamedMockProvider { name, model });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

pub(super) fn wait_for_model_picker_load(app: &mut App) {
    let start = Instant::now();
    while app.pending_model_picker_load.is_some() {
        app.poll_model_picker_load();
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "timed out waiting for async model picker load"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn create_refresh_summary_test_app(
    summary: crate::provider::ModelCatalogRefreshSummary,
) -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(RefreshSummaryProvider { summary });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

pub(super) fn create_openrouter_spec_capture_test_app() -> (App, StdArc<StdMutex<Vec<String>>>) {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let set_model_calls = StdArc::new(StdMutex::new(Vec::new()));
    let provider: Arc<dyn Provider> = Arc::new(OpenRouterSpecCaptureProvider {
        set_model_calls: set_model_calls.clone(),
    });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    (app, set_model_calls)
}
