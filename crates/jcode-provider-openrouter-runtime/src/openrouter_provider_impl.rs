// Purpose: Coordinate turn dispatch, model changes, reasoning controls, discovery and session forks.
// Invariants: Check chat eligibility before dispatch and preserve explicit pins while giving forks independent conversation IDs.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/background_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/endpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-provider-openrouter/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
// ├── crates/jcode-provider-openrouter-runtime/src/issue_1056_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/muse_native_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/named_chat_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/ollama_context_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_catalog_merge_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_input_modalities_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_stream_options_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/azure_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/catalog_refresh.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/context_limits.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_requests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/effort_selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/image_input.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/model_switching.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/named_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_history.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/reasoning_wire.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_wire_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/wire_cases_1_tests.rs
use super::*;
use jcode_base::provider::{ModelCatalogRefreshSummary, summarize_model_catalog_refresh};

#[async_trait]
impl Provider for OpenRouterProvider {
    fn set_session_id(&self, session_id: &str) {
        if !session_id.is_empty() {
            let id = self.cache_session_id.lock();
            *id.unwrap_or_else(|p| p.into_inner()) = Some(session_id.to_owned());
        }
    }

    fn config_profile(&self) -> Option<String> {
        self.profile_id.clone()
    }

    fn gateway_binding(&self) -> Option<String> {
        self.profile_id.as_ref()?;
        jcode_base::provider_catalog::gateway_binding("openai-compatible", &self.api_base)
    }

    fn runtime_display_name(&self) -> String {
        OpenRouterProvider::runtime_display_name(self)
    }

    fn supports_provider_routing_features(&self) -> bool {
        OpenRouterProvider::supports_provider_routing_features(self)
    }

    fn direct_openai_compatible_route_parts(&self) -> Option<(String, String, String)> {
        OpenRouterProvider::direct_openai_compatible_route_parts(self)
    }

    fn explicit_provider_pin_for_current_model(&self) -> Option<String> {
        OpenRouterProvider::explicit_provider_pin_for_current_model(self)
    }

    fn maybe_schedule_endpoint_refresh_for_display(
        &self,
        model: &str,
        cache_age_secs: Option<u64>,
        context: &'static str,
    ) -> bool {
        OpenRouterProvider::maybe_schedule_endpoint_refresh_for_display(
            self,
            model,
            cache_age_secs,
            context,
        )
    }

    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let model = self.model.read().await.clone();
        anyhow::ensure!(
            self.model_supports_chat(&model),
            "Model '{}' is not configured as chat-capable",
            model
        );
        // Direct callers can bypass MultiProvider. Check the exact model this
        // request will use before dispatching to Azure or a Responses adapter.
        if messages
            .iter()
            .flat_map(|message| &message.content)
            .any(|block| matches!(block, ContentBlock::Video { .. }))
            && !self.model_supports_video_input(&model)
        {
            return Err(jcode_base::message::video::unsupported(&model));
        }
        if self.profile_id.as_deref() == Some("muse-subscription") {
            jcode_base::auth::muse::ensure_enabled()?;
            let client = jcode_base::auth::muse::http_client()?;
            jcode_base::auth::muse::refresh_if_needed(&client).await?;
        }
        if self.builtin_azure {
            return self.complete_azure_responses(messages, tools, system).await;
        }
        self.complete_compatible(messages, tools, system, model)
            .await
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn display_name(&self) -> String {
        self.runtime_display_name()
    }

    fn model(&self) -> String {
        self.current_model_id()
    }

    fn supports_image_input(&self) -> bool {
        self.accepts_image_input()
    }

    fn model_metadata(&self, model: &str) -> Option<jcode_provider_core::ModelMetadata> {
        self.profile_id.as_deref()?;
        let configured = self.model_config(model)?;
        let input = configured.input.clone();
        Some(jcode_provider_core::ModelMetadata {
            context_window: configured.context_window.or_else(|| {
                jcode_provider_core::context_limit_for_model_with_provider(
                    model,
                    Some("openai-compatible"),
                )
            }),
            max_input_tokens: configured.max_input_tokens,
            max_output_tokens: configured.max_output_tokens,
            supports_chat: configured.supports_chat,
            supports_thinking: configured.supports_thinking,
            input_modalities: input.clone(),
            output_modalities: configured.output.clone(),
            supported_endpoints: configured.supported_endpoints.clone(),
            reasoning_efforts: configured.reasoning_efforts.clone(),
            supports_image_input: (!input.is_empty()).then(|| {
                input
                    .iter()
                    .any(|modality| modality.eq_ignore_ascii_case("image"))
            }),
            supports_tool_calls: configured.supports_tool_calls,
            supports_streaming: configured.supports_streaming,
            supports_structured_outputs: configured.supports_structured_outputs,
            ..Default::default()
        })
    }

    fn supports_video_input(&self) -> bool {
        self.model_supports_video_input(&self.model())
    }

    fn set_model(&self, model: &str) -> Result<()> {
        // OpenRouter accepts any model ID - validation happens at API call time
        // This allows using any model without needing to pre-fetch the list
        let trimmed = model.trim();
        if trimmed.is_empty() {
            anyhow::bail!("OpenRouter/OpenAI-compatible model cannot be empty");
        }

        // Session restore persists the model as `<provider-key>:<model>` so the
        // right slot can be reconstructed (see
        // `MultiProvider::model_switch_request_for_session_*`). `MultiProvider`
        // strips this prefix when routing, but the standalone `OpenRouterProvider`
        // used for a named OpenAI-compatible profile does not, so the prefixed
        // string would leak to the upstream API and be rejected as an invalid
        // model id. Normalize the session-routing prefix back to the bare model
        // id here, while leaving built-in routing prefixes (claude:, openai:, ...)
        // untouched so cross-provider switches from a saved session still work.
        let trimmed = self.strip_session_profile_prefix(trimmed);

        let (model_id, provider) = if self.supports_provider_features {
            let (model_id, provider) = parse_model_spec(trimmed);
            let model_id = if provider.is_some() {
                jcode_base::provider::openrouter_catalog_model_id(&model_id).unwrap_or(model_id)
            } else {
                model_id
            };
            (model_id, provider)
        } else {
            // Generic OpenAI-compatible backends often use arbitrary model IDs.
            // Only real OpenRouter supports the model@provider pin syntax, so
            // preserve the caller's model string exactly for custom endpoints.
            (trimmed.to_string(), None)
        };
        if self.profile_id.is_some() && !self.model_supports_chat(&model_id) {
            anyhow::bail!(
                "Model '{}' is not configured as chat-capable for provider profile '{}'.",
                model_id,
                self.profile_id.as_deref().unwrap_or_default()
            );
        }
        if let Ok(mut current) = self.model.try_write() {
            *current = model_id.clone();
        } else {
            return Err(anyhow::anyhow!(
                "Cannot change model while a request is in progress"
            ));
        }

        if self.supports_provider_features {
            if let Some(provider) = provider {
                self.set_explicit_pin(&model_id, provider);
            } else {
                self.clear_pin_if_model_changed(&model_id, true);
            }
        } else {
            self.clear_pin_if_model_changed(&model_id, true);
        }

        if (self.builtin_azure
            || Self::profile_supports_openai_reasoning_effort(self.profile_id.as_deref()))
            || self
                .model_reasoning_config()
                .and_then(|config| config.1.as_ref())
                .is_some()
        {
            let configured = self.configured_effort_for_model();
            if let Ok(mut effort) = self.reasoning_effort.try_write() {
                *effort = configured;
            }
        }

        let stored_effort = self
            .reasoning_effort
            .try_read()
            .ok()
            .and_then(|effort| effort.clone());
        if let Some(stored_effort) = stored_effort
            && !jcode_base::prompt::is_swarm_effort(&stored_effort)
            && !self.available_efforts().contains(&stored_effort.as_str())
            && let Ok(mut effort) = self.reasoning_effort.try_write()
        {
            *effort = None;
        }

        Ok(())
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.current_reasoning_effort()
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        if !self.supports_any_reasoning_effort() {
            anyhow::bail!(
                "Reasoning effort is not supported by the current model/profile. It works for OpenRouter, DeepSeek-family and GPT-family reasoning models, and profiles with supports_reasoning_effort = true."
            );
        }
        let requested = effort.trim().to_ascii_lowercase();
        let mut accepted = self.available_efforts().contains(&requested.as_str());
        if !self.supports_deepseek_reasoning_effort()
            && !self.supports_openai_reasoning_effort()
            && requested == "max"
        {
            accepted = true;
        }
        if !requested.is_empty() && !accepted {
            anyhow::bail!(
                "Reasoning effort '{}' is not supported by the current model/profile (available: {})",
                effort,
                self.available_efforts().join(", ")
            );
        }
        let normalized = self.normalize_reasoning_effort_for_self(&requested);
        let mut current = self.reasoning_effort.try_write().map_err(|_| {
            anyhow::anyhow!("Cannot change reasoning effort while a request is in progress")
        })?;
        *current = normalized;
        Ok(())
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        self.selectable_efforts()
    }

    fn available_models(&self) -> Vec<&'static str> {
        // Dynamic catalog. Use available_models_display for cached models.
        vec![]
    }

    fn available_models_display(&self) -> Vec<String> {
        self.display_models()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.display_models()
    }

    fn model_routes(&self) -> Vec<jcode_provider_core::ModelRoute> {
        let (provider_label, api_method, detail) = self
            .direct_openai_compatible_route_parts()
            .unwrap_or_else(|| {
                (
                    "OpenRouter".to_string(),
                    "openrouter".to_string(),
                    String::new(),
                )
            });
        let live_model_ids = self.cached_live_model_ids_for_display();
        let static_model_ids: HashSet<String> = self.static_models.iter().cloned().collect();
        let is_direct_profile = self.profile_id.is_some();

        self.available_models_display()
            .into_iter()
            .filter(|model| jcode_base::provider::is_listable_model_name(model))
            .map(|model| {
                let fallback_not_live = is_direct_profile
                    && live_model_ids
                        .as_ref()
                        .map(|live| !live.contains(&model))
                        .unwrap_or_else(|| static_model_ids.contains(&model));
                let route_detail = if fallback_not_live {
                    if detail.trim().is_empty() {
                        "fallback: static provider model list".to_string()
                    } else {
                        format!("{}; fallback: static provider model list", detail)
                    }
                } else {
                    detail.clone()
                };
                jcode_provider_core::ModelRoute {
                    catalog_metadata: None,
                    model,
                    provider: provider_label.clone(),
                    api_method: api_method.clone(),
                    available: true,
                    detail: route_detail,
                    usage: None,
                    cheapness: None,
                }
            })
            .collect()
    }

    async fn prefetch_models(&self) -> Result<()> {
        if !self.supports_model_catalog {
            return Ok(());
        }

        let models = self.fetch_models().await?;
        self.promote_placeholder_default_model(&models);
        if self.supports_provider_features {
            // Also prefetch endpoints for the current model so preferred_provider() works immediately.
            let model = self.model();
            if load_endpoints_disk_cache(&model).is_none() {
                let _ = self.fetch_endpoints(&model).await;
            }
        }
        Ok(())
    }

    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();

        let refreshed_models = self.refresh_models().await?;
        self.promote_placeholder_default_model(&refreshed_models);

        if self.supports_provider_features {
            let mut targets = Vec::new();
            let mut seen = HashSet::new();
            let push_target =
                |targets: &mut Vec<String>, seen: &mut HashSet<String>, model: String| {
                    if !model.trim().is_empty() && seen.insert(model.clone()) {
                        targets.push(model);
                    }
                };

            push_target(&mut targets, &mut seen, self.model());

            for model in refreshed_models.iter().map(|info| info.id.clone()).take(16) {
                push_target(&mut targets, &mut seen, model);
            }

            for model in refreshed_models.iter().map(|info| info.id.clone()) {
                if load_endpoints_disk_cache_public(&model).is_some() {
                    push_target(&mut targets, &mut seen, model);
                }
                if targets.len() >= 24 {
                    break;
                }
            }

            futures::stream::iter(targets)
                .for_each_concurrent(4, |model| async move {
                    let _ = self.refresh_endpoints(&model).await;
                })
                .await;
        }

        let after_models = self.available_models_display();
        let after_routes = self.model_routes();
        Ok(summarize_model_catalog_refresh(
            before_models,
            after_models,
            before_routes,
            after_routes,
        ))
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn preferred_provider(&self) -> Option<String> {
        self.preferred_provider()
    }

    fn context_window(&self) -> usize {
        self.context_window_for_model(&self.model(), self.name())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            client: self.client.clone(),
            model: Arc::new(RwLock::new(
                self.model.try_read().map(|m| m.clone()).unwrap_or_default(),
            )),
            reasoning_effort: Arc::new(RwLock::new(self.reasoning_effort())),
            api_base: self.api_base.clone(),
            auth: self.auth.clone(),
            supports_provider_features: self.supports_provider_features,
            supports_model_catalog: self.supports_model_catalog,
            profile_id: self.profile_id.clone(),
            builtin_azure: self.builtin_azure,
            reasoning_effort_support: self.reasoning_effort_support,
            disable_reasoning_heuristics: self.disable_reasoning_heuristics,
            static_reasoning_config: self.static_reasoning_config.clone(),
            max_tokens: self.max_tokens,
            extra_body: self.extra_body.clone(),
            thinking_prefill_seed: self.thinking_prefill_seed.clone(),
            thinking_prefill_name: self.thinking_prefill_name.clone(),
            thinking_prefill_non_kimi: self.thinking_prefill_non_kimi,
            static_models: self.static_models.clone(),
            static_model_config: self.static_model_config.clone(),
            static_context_limits: self.static_context_limits.clone(),
            static_image_input_support: self.static_image_input_support.clone(),
            send_openrouter_headers: self.send_openrouter_headers,
            // A fork is a new conversation (new session or subagent), so it
            // gets its own stable id.
            conversation_id: new_conversation_id(),
            cache_session_id: Mutex::new(None),
            models_cache: Arc::clone(&self.models_cache),
            model_catalog_refresh: Arc::clone(&self.model_catalog_refresh),
            provider_routing: Arc::new(RwLock::new(
                self.provider_routing
                    .try_read()
                    .map(|r| r.clone())
                    .unwrap_or_default(),
            )),
            provider_pin: Arc::new(Mutex::new(
                self.provider_pin
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            )),
            endpoints_cache: Arc::clone(&self.endpoints_cache),
            endpoint_refresh: Arc::clone(&self.endpoint_refresh),
        })
    }
}
