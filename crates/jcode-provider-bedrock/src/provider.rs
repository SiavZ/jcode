// Purpose: Dispatch Converse streams and publish switchable routes, model limits and refresh results through Provider.
// Invariants: Respect model capabilities and configured effort, return explicit errors without SDK support and preserve catalog data on fork.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: aws-sdk-bedrockruntime [runtime]
// ├── external: aws-smithy-types [runtime]
// ├── external: futures [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// └── crates/jcode-provider-bedrock/src/tests/routes.rs
use super::*;

impl BedrockProvider {
    #[cfg(feature = "aws-sdk")]
    pub(super) fn additional_request_fields(&self) -> Result<Option<aws_smithy_types::Document>> {
        let Some(effort) = self.reasoning_effort() else {
            return Ok(None);
        };
        let effort = effort.trim().to_ascii_lowercase();
        if !matches!(effort.as_str(), "low" | "medium" | "high" | "xhigh" | "max") {
            anyhow::bail!(
                "Invalid JCODE_BEDROCK_EFFORT: expected low, medium, high, xhigh, or max"
            );
        }
        Ok(Some(Self::json_to_document(
            &json!({"output_config": {"effort": effort}}),
        )))
    }
}

#[async_trait]
impl Provider for BedrockProvider {
    #[cfg(feature = "aws-sdk")]
    async fn complete(
        &self,
        messages: &[JMessage],
        tools: &[ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Self::validate_credentials_if_requested().await?;
        let (client, auth_method) = Self::runtime_client().await;
        let model = Self::opus_default_route(
            &self.model(),
            client.config().region().map(|region| region.as_ref()),
        )?;
        let info = Self::model_info(&model);
        let request_messages = Self::to_bedrock_messages(messages, info.supports_vision)?;
        let tool_config = if info.supports_tools {
            Self::tool_config(tools)
        } else {
            None
        };
        let inference_config = Self::inference_config(&model);
        let additional_fields = self.additional_request_fields()?;
        let system_blocks = if system.trim().is_empty() {
            None
        } else {
            Some(vec![SystemContentBlock::Text(system.to_string())])
        };
        let message_items = match serde_json::to_value(messages) {
            Ok(Value::Array(items)) => items,
            Ok(_) => {
                jcode_logging::warn("Bedrock canonical messages did not serialize as an array");
                Vec::new()
            }
            Err(error) => {
                jcode_logging::warn(&format!(
                    "Bedrock canonical message serialization failed: {error}"
                ));
                Vec::new()
            }
        };
        let system_value = (!system.trim().is_empty()).then(|| Value::String(system.to_string()));
        let tools_value = if info.supports_tools && !tools.is_empty() {
            match serde_json::to_value(tools) {
                Ok(value) => Some(value),
                Err(error) => {
                    jcode_logging::warn(&format!(
                        "Bedrock canonical tool serialization failed: {error}"
                    ));
                    None
                }
            }
        } else {
            None
        };
        let payload = json!({
            "model": &model,
            "system": system_value.as_ref(),
            "messages": &message_items,
            "tools": tools_value.as_ref(),
            "supports_tools": info.supports_tools,
            "supports_vision": info.supports_vision,
            "inference_config_present": inference_config.is_some(),
        });
        jcode_provider_core::log_provider_canonical_input(
            "bedrock",
            &model,
            "bedrock_converse_logical",
            &payload,
            &message_items,
            system_value.as_ref(),
            tools_value.as_ref(),
            Some(if info.supports_tools { tools.len() } else { 0 }),
            &[
                ("supports_tools", info.supports_tools.to_string()),
                ("supports_vision", info.supports_vision.to_string()),
                (
                    "inference_config_present",
                    inference_config.is_some().to_string(),
                ),
            ],
        );
        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(64);
        let recorder = self.usage_recorder;
        tokio::spawn(async move {
            let mut req = client
                .converse_stream()
                .model_id(model.clone())
                .set_additional_model_request_fields(additional_fields)
                .set_messages(Some(request_messages));
            if let Some(system_blocks) = system_blocks {
                req = req.set_system(Some(system_blocks));
            }
            if let Some(tool_config) = tool_config {
                req = req.tool_config(tool_config);
            }
            if let Some(inference_config) = inference_config {
                req = req.inference_config(inference_config);
            }
            let report_error = async |message: String| {
                let error = anyhow::anyhow!(Self::classify_error_message(&message));
                if tx.send(Err(error)).await.is_err() {
                    jcode_logging::debug("Bedrock stream receiver closed before error delivery");
                }
            };
            let mut stream = match req.send().await {
                Ok(resp) => resp.stream,
                Err(err) => {
                    report_error(Self::sdk_error_message(&err)).await;
                    return;
                }
            };
            if tx
                .send(Ok(StreamEvent::ServingRoute {
                    model: model.clone(),
                    auth_method,
                }))
                .await
                .is_err()
            {
                return;
            }
            let mut in_tool = false;
            // Converse delivers usage metadata *after* MessageStop. A caller
            // may stop polling at MessageEnd, so defer it until metadata lands.
            let mut stop_reason = None;
            let mut usage = None;
            loop {
                let event = match stream.recv().await {
                    Ok(Some(event)) => event,
                    Ok(None) => break,
                    Err(err) => {
                        finish_response(&tx, recorder, model, usage, None).await;
                        report_error(Self::sdk_error_message(&err)).await;
                        return;
                    }
                };
                let event = match event {
                    ConverseStreamOutput::ContentBlockStart(start) => {
                        let Some(ContentBlockStart::ToolUse(tool)) = start.start else {
                            continue;
                        };
                        in_tool = true;
                        StreamEvent::ToolUseStart {
                            id: tool.tool_use_id().to_string(),
                            name: tool.name().to_string(),
                        }
                    }
                    ConverseStreamOutput::ContentBlockDelta(delta) => match delta.delta {
                        Some(ContentBlockDelta::Text(text)) => StreamEvent::TextDelta(text),
                        Some(ContentBlockDelta::ToolUse(tool)) if !tool.input().is_empty() => {
                            StreamEvent::ToolInputDelta(tool.input().to_string())
                        }
                        Some(ContentBlockDelta::ReasoningContent(
                            ReasoningContentBlockDelta::Text(text),
                        )) => StreamEvent::ThinkingDelta(text),
                        _ => continue,
                    },
                    ConverseStreamOutput::ContentBlockStop(_) if in_tool => {
                        in_tool = false;
                        StreamEvent::ToolUseEnd
                    }
                    ConverseStreamOutput::MessageStop(stop) => {
                        stop_reason = Some(format!("{:?}", stop.stop_reason()));
                        continue;
                    }
                    ConverseStreamOutput::Metadata(meta) => {
                        if let Some(report) = meta.usage() {
                            usage = Some(bedrock_token_usage(report));
                        }
                        continue;
                    }
                    _ => continue,
                };
                if tx.send(Ok(event)).await.is_err() {
                    break;
                }
            }
            finish_response(&tx, recorder, model, usage, stop_reason).await;
        });
        Ok(Box::pin(ReceiverStream::new(rx))
            as Pin<
                Box<dyn futures::Stream<Item = Result<StreamEvent>> + Send>,
            >)
    }

    #[cfg(not(feature = "aws-sdk"))]
    async fn complete(
        &self,
        _messages: &[JMessage],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(NO_AWS_SDK_SUPPORT))
    }

    fn name(&self) -> &str {
        "bedrock"
    }

    fn model(&self) -> String {
        self.model.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn reasoning_effort(&self) -> Option<String> {
        if Self::normalize_model_id(&self.model()) != DEFAULT_MODEL {
            return None;
        }
        Some(
            self.effort
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
                .unwrap_or_else(|| "low".to_string()),
        )
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        let effort = effort.trim().to_ascii_lowercase();
        if !matches!(
            effort.as_str(),
            "low" | "medium" | "high" | "xhigh" | "max" | "default"
        ) {
            anyhow::bail!(
                "Bedrock Opus 5.5 effort must be low, medium, high, xhigh, max, or default"
            );
        }
        *self.effort.write().unwrap_or_else(|p| p.into_inner()) =
            (effort != "default").then_some(effort);
        Ok(())
    }

    fn supports_image_input(&self) -> bool {
        Self::model_info(&self.model()).supports_vision
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let model = model.trim();
        let model = self
            .profile_route_for_model(model)
            .unwrap_or_else(|| model.to_string());
        *self.model.write().unwrap_or_else(|p| p.into_inner()) = model;
        Ok(())
    }

    fn available_models(&self) -> Vec<&'static str> {
        Self::known_models()
    }

    fn available_models_display(&self) -> Vec<String> {
        self.all_display_models()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.all_display_models()
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        let legacy_models = self
            .legacy_models
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|error| {
                jcode_logging::warn(&format!("Bedrock legacy models unavailable: {error}"));
                HashSet::new()
            });
        let profile_required_models = self
            .profile_required_models
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_else(|error| {
                jcode_logging::warn(&format!(
                    "Bedrock profile requirements unavailable: {error}"
                ));
                HashSet::new()
            });
        self.all_display_models()
            .into_iter()
            .map(|model| {
                let info = Self::model_info(&model);
                let is_legacy = legacy_models.contains(&model);
                let profile_foundation = Self::foundation_model_id_from_profile_id(&model);
                let missing_required_profile = profile_foundation.is_none()
                    && profile_required_models.contains(&model)
                    && self.profile_route_for_model(&model).is_none();
                let mut features = Vec::new();
                if info.supports_tools {
                    features.push("tools");
                } else {
                    features.push("no tools");
                }
                if info.supports_vision {
                    features.push("vision");
                }
                if info.supports_reasoning {
                    features.push("reasoning");
                }
                ModelRoute {
                    catalog_metadata: None,
                    model: model.clone(),
                    provider: "AWS Bedrock".to_string(),
                    api_method: "bedrock".to_string(),
                    available: !is_legacy && !missing_required_profile,
                    detail: if is_legacy {
                        "legacy Bedrock model; choose an active model or inference profile"
                            .to_string()
                    } else if missing_required_profile {
                        "requires an inference profile; run /refresh-model-list or allow bedrock:ListInferenceProfiles"
                            .to_string()
                    } else {
                        let mut parts = Vec::new();
                        if let Some(foundation) = profile_foundation {
                            parts.push(format!("inference profile for {}", foundation));
                        }
                        parts.push(format!("context ~{} tokens", info.context_tokens));
                        parts.push(format!("max output ~{}", info.max_output_tokens));
                        parts.push(features.join(", "));
                        format!(
                            "ConverseStream · {}",
                            parts
                                .into_iter()
                                .filter(|part| !part.trim().is_empty())
                                .collect::<Vec<_>>()
                                .join(" · ")
                        )
                    },
                    usage: None,
                    cheapness: Self::route_pricing(&model),
                }
            })
            .collect()
    }

    #[cfg(feature = "aws-sdk")]
    async fn prefetch_models(&self) -> Result<()> {
        self.refresh_catalog().await.map(|_| ())
    }

    #[cfg(not(feature = "aws-sdk"))]
    async fn prefetch_models(&self) -> Result<()> {
        // No live catalog without the AWS SDK; cached/known models still work.
        Ok(())
    }

    #[cfg(feature = "aws-sdk")]
    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        self.refresh_catalog().await?;
        let after_models = self.available_models_display();
        let after_routes = self.model_routes();
        Ok(summarize_model_catalog_refresh(
            before_models,
            after_models,
            before_routes,
            after_routes,
        ))
    }

    #[cfg(not(feature = "aws-sdk"))]
    async fn refresh_model_catalog(&self) -> Result<ModelCatalogRefreshSummary> {
        Err(anyhow::anyhow!(NO_AWS_SDK_SUPPORT))
    }

    fn context_window(&self) -> usize {
        Self::model_info(&self.model()).context_tokens
    }

    fn supports_compaction(&self) -> bool {
        true
    }

    fn uses_jcode_compaction(&self) -> bool {
        true
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            usage_recorder: self.usage_recorder,
            model: Arc::new(RwLock::new(self.model())),
            effort: Arc::new(RwLock::new(
                self.effort
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone(),
            )),
            fetched_models: self.fetched_models.clone(),
            fetched_inference_profiles: self.fetched_inference_profiles.clone(),
            profile_required_models: self.profile_required_models.clone(),
            inference_profile_routes: self.inference_profile_routes.clone(),
            legacy_models: self.legacy_models.clone(),
        })
    }
}
