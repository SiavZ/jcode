// Purpose: Supply isolated Antigravity, multi-provider and failing switch fixtures for model picker tests.
// Invariants: Expose controlled routes and predictable selection results without issuing completions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/support_failover/part_02/picker_providers.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_failures.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
use super::*;

#[derive(Clone)]
struct AntigravityMockProvider {
    model: StdArc<StdMutex<String>>,
}

#[async_trait::async_trait]
impl Provider for AntigravityMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("AntigravityMockProvider")
    }

    fn name(&self) -> &str {
        "Antigravity"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let resolved = model
            .strip_prefix("antigravity:")
            .unwrap_or(model)
            .to_string();
        *self.model.lock().unwrap() = resolved;
        Ok(())
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-sonnet-4-6".to_string(),
                provider: "Antigravity".to_string(),
                api_method: "cli".to_string(),
                available: true,
                detail: "cached catalog".to_string(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-oss-120b-medium".to_string(),
                provider: "Antigravity".to_string(),
                api_method: "cli".to_string(),
                available: true,
                detail: "cached catalog".to_string(),
                usage: None,
                cheapness: None,
            },
        ]
    }

    fn available_models_display(&self) -> Vec<String> {
        vec![
            "claude-sonnet-4-6".to_string(),
            "gpt-oss-120b-medium".to_string(),
        ]
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

pub(super) fn create_antigravity_picker_test_app() -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(AntigravityMockProvider {
        model: StdArc::new(StdMutex::new("default".to_string())),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

#[derive(Clone)]
struct LoginSmokeModelProvider;

#[async_trait::async_trait]
impl Provider for LoginSmokeModelProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("LoginSmokeModelProvider")
    }

    fn name(&self) -> &str {
        "login-smoke"
    }

    fn model(&self) -> String {
        "gpt-5.4".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.4".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.4".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-api-key".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "openai/gpt-5.5".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "glm-51-nvfp4".to_string(),
                provider: "Comtegra GPU Cloud".to_string(),
                api_method: "openai-compatible:comtegra".to_string(),
                available: true,
                detail: "recently added · https://llm.comtegra.cloud/v1".to_string(),
                usage: None,
                cheapness: None,
            },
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
                model: "deepseek/deepseek-v4-pro".to_string(),
                provider: "auto".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "deepseek/deepseek-v4-pro".to_string(),
                provider: "DeepSeek".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "moonshotai/kimi-k2.5".to_string(),
                provider: "auto".to_string(),
                api_method: "openrouter".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ]
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

pub(super) fn create_login_smoke_model_app() -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(LoginSmokeModelProvider);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

#[derive(Clone)]
struct FailingModelSwitchProvider;

#[async_trait::async_trait]
impl Provider for FailingModelSwitchProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("FailingModelSwitchProvider")
    }

    fn name(&self) -> &str {
        "failing-model-switch"
    }

    fn model(&self) -> String {
        "gpt-5.4".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![crate::provider::ModelRoute {
            catalog_metadata: None,
            model: "claude-opus-4.6".to_string(),
            provider: "Copilot".to_string(),
            api_method: "copilot".to_string(),
            available: true,
            detail: String::new(),
            usage: None,
            cheapness: None,
        }]
    }

    fn set_model(&self, _model: &str) -> Result<()> {
        anyhow::bail!("credentials expired")
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

pub(super) fn create_failing_model_switch_test_app() -> App {
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let provider: Arc<dyn Provider> = Arc::new(FailingModelSwitchProvider);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}
