// Purpose: Hydrate a picker with mixed providers and inspect filterable model text.
// Invariants: Retain provider and method identity when asynchronous routes replace the initial entries.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/provider_labels.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct MixedModelRoutesProvider {
    model: StdArc<StdMutex<String>>,
}

impl MixedModelRoutesProvider {
    fn routes() -> Vec<crate::provider::ModelRoute> {
        vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.5".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "claude-opus-4-6".to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "Qwen/Qwen3-Coder-480B-A35B-Instruct".to_string(),
                provider: "Chutes".to_string(),
                api_method: "openai-compatible:chutes".to_string(),
                available: true,
                detail: "https://llm.chutes.ai/v1".to_string(),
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
        ]
    }
}

#[async_trait::async_trait]
impl Provider for MixedModelRoutesProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("MixedModelRoutesProvider")
    }

    fn name(&self) -> &str {
        "mixed"
    }

    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

    fn available_models_display(&self) -> Vec<String> {
        Self::routes()
            .into_iter()
            .map(|route| route.model)
            .collect()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        Self::routes()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let model = model.strip_prefix("chutes:").unwrap_or(model);
        if !Self::routes().iter().any(|route| route.model == model) {
            anyhow::bail!("model {model} is not available in the mixed catalog");
        }
        *self.model.lock().unwrap() = model.to_string();
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_model_picker_state_space_preserves_provider_labels_after_route_hydration() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let provider: Arc<dyn Provider> = Arc::new(MixedModelRoutesProvider {
            model: StdArc::new(StdMutex::new("gpt-5.5".to_string())),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;
        app.recent_authenticated_provider = Some(("chutes".to_string(), Instant::now()));

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("hydrated mixed-provider model picker should be open");
        let mut routes_by_model = std::collections::BTreeMap::new();
        for entry in &picker.entries {
            let route = entry
                .active_option()
                .expect("model picker entry should have an active route");
            routes_by_model.insert(
                entry.name.clone(),
                (route.provider.clone(), route.api_method.clone()),
            );
        }

        // Models with reasoning-effort support keep one row per route (the
        // level is picked in a second step); the hydrated route is preserved.
        assert_eq!(
            routes_by_model.get("gpt-5.5"),
            Some(&("OpenAI".to_string(), "openai-oauth".to_string()))
        );
        assert_eq!(
            routes_by_model.get("claude-opus-4-6"),
            Some(&("Anthropic".to_string(), "claude-oauth".to_string()))
        );
        assert_eq!(
            routes_by_model.get("Qwen/Qwen3-Coder-480B-A35B-Instruct"),
            Some(&("Chutes".to_string(), "openai-compatible:chutes".to_string()))
        );
        assert_eq!(
            routes_by_model.get("deepseek/deepseek-v4-pro"),
            Some(&("auto".to_string(), "openrouter".to_string()))
        );

        let chutes_rows = picker
            .entries
            .iter()
            .filter(|entry| {
                entry
                    .active_option()
                    .map(|route| route.provider == "Chutes")
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(
            chutes_rows, 1,
            "opening the model list must not collapse every route to the recently authenticated direct provider: {:?}",
            routes_by_model
        );
    });
}

#[test]
fn test_model_picker_filter_text_includes_provider_and_method() {
    let entry = crate::tui::PickerEntry {
        name: "glm-51-nvfp4".to_string(),
        options: vec![crate::tui::PickerOption {
            provider: "Comtegra GPU Cloud".to_string(),
            api_method: "openai-compatible:comtegra".to_string(),
            available: true,
            detail: "https://llm.comtegra.cloud/v1".to_string(),
            estimated_reference_cost_micros: None,
        }],
        action: crate::tui::PickerAction::Model,
        selected_option: 0,
        is_current: false,
        is_default: false,
        is_favorite: false,
        recommended: false,
        recommendation_rank: usize::MAX,
        usage_score: 0,
        old: false,
        created_date: None,
        effort: None,
    };

    let filter_text = crate::tui::PickerKind::Model.filter_text(&entry);
    assert!(filter_text.contains("glm-51-nvfp4"));
    assert!(filter_text.contains("Comtegra GPU Cloud"));
    assert!(filter_text.contains("openai-compatible:comtegra"));
}
