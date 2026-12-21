// Purpose: Route Gemini turns to native interactions or streaming generation and expose credential-aware model lists, refresh and forks.
// Invariants: Keep the selected model on 404, flush UTF-8 and SSE tails and keep forked model selection independent of shared caches.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/catalog_refresh.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// ├── crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini/src/thinking.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: reqwest [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/developer_api_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// └── crates/jcode-provider-gemini-runtime/src/lib.rs
use super::interactions::{stream_interaction, uses_interactions};
use super::*;
use jcode_base::provider_activity::{AttemptUsage, UsageDestination};
use jcode_provider_core::recovery::turn_stop;

// The provider boundary is also consumed via Display, which by default
// exposes only the outermost anyhow context, not the HTTP cause.
pub(super) fn visible_error(error: anyhow::Error) -> anyhow::Error {
    match turn_stop(&format!("{error:#}")) {
        Some(stop) => error.context(stop.marker()),
        None => error,
    }
}

fn decode_chunk(
    envelope: GeminiSseEnvelope,
    data: &str,
) -> Result<Option<VertexGenerateContentResponse>> {
    decode_sse_chunk(envelope, data)
        .context("Failed to decode Gemini SSE chunk")
        .map_err(visible_error)
}

async fn consume_gemini_sse_stream(
    response: reqwest::Response,
    envelope: GeminiSseEnvelope,
    tx: &mpsc::Sender<Result<StreamEvent>>,
    spend: &mut AttemptUsage,
) -> Result<GeminiStreamFinish> {
    let mut byte_stream = response.bytes_stream();
    let mut utf8 = jcode_base::util::Utf8StreamDecoder::new();
    let mut sse = GeminiSseParser::new();
    let mut acc = GeminiStreamAccumulator::new("Gemini", true, false);
    let mut next_call_id = || Uuid::new_v4().to_string();

    while let Some(chunk_res) = byte_stream.next().await {
        let bytes = chunk_res.context("Failed reading Gemini SSE stream")?;
        let text = utf8.decode(&bytes);
        for data in sse.push(&text) {
            let Some(resp) = decode_chunk(envelope, &data)? else {
                continue;
            };
            let result = acc.push_response(resp, &mut next_call_id);
            for event in result.events {
                spend.observe(&event);
                if tx.send(Ok(event)).await.is_err() {
                    return Ok(GeminiStreamFinish::Completed { events: Vec::new() });
                }
            }
        }
    }

    let trailing = utf8.flush();
    for data in sse.push(&trailing).into_iter().chain(sse.finish()) {
        let Some(resp) = decode_chunk(envelope, &data)? else {
            continue;
        };
        let result = acc.push_response(resp, &mut next_call_id);
        for event in result.events {
            spend.observe(&event);
            if tx.send(Ok(event)).await.is_err() {
                return Ok(GeminiStreamFinish::Completed { events: Vec::new() });
            }
        }
    }

    Ok(acc.finish())
}

#[async_trait]
impl Provider for GeminiProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let model = self.model();
        if messages
            .iter()
            .flat_map(|m| &m.content)
            .any(|block| matches!(block, jcode_message_types::ContentBlock::Video { .. }))
            && !jcode_provider_gemini::model_supports_video_input(&model)
        {
            return Err(jcode_base::message::video::unsupported(&model));
        }
        let messages = messages.to_vec();
        let tools = tools.to_vec();
        let system = system.to_string();
        let resume_session_id = resume_session_id.map(|value| value.to_string());
        let provider = self.clone();
        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(100);

        let owner = tx.clone();
        let request = async move |spend: &mut AttemptUsage| {
            let _ = tx
                .send(Ok(StreamEvent::ConnectionType {
                    connection: "https".to_string(),
                }))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::ConnectionPhase {
                    phase: ConnectionPhase::Authenticating,
                }))
                .await;

            let state = match provider.ensure_state().await {
                Ok(state) => state,
                Err(err) => {
                    let _ = tx.send(Err(visible_error(err))).await;
                    return;
                }
            };

            let _ = tx
                .send(Ok(StreamEvent::SessionId(
                    resume_session_id
                        .clone()
                        .unwrap_or_else(|| state.session_id.clone()),
                )))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::ConnectionPhase {
                    phase: ConnectionPhase::SendingRequest,
                }))
                .await;
            let _ = tx
                .send(Ok(StreamEvent::ConnectionPhase {
                    phase: ConnectionPhase::WaitingForResponse,
                }))
                .await;

            if let GeminiAuthMode::ApiKey(api_key) = GeminiProvider::auth_mode()
                && GeminiProvider::native_deferred_route(&model)
                && uses_interactions(&messages, &tools)
            {
                stream_interaction(&provider, &tx, &api_key, &model, &messages, &tools, &system)
                    .await;
                return;
            }

            let mut thinking_mode = GeminiThinkingRequestMode::Full;
            let (response, envelope) = loop {
                match provider
                    .stream_generate_content(
                        &state,
                        &model,
                        &messages,
                        &tools,
                        &system,
                        resume_session_id.as_deref(),
                        thinking_mode,
                    )
                    .await
                {
                    Ok(pair) => break pair,
                    Err(err) => {
                        let err_str = format!("{err:#}");
                        // Check before decorating a 404, changing parameters or
                        // saving a learned schema quirk for future requests.
                        if let Some(stop) = turn_stop(&err_str) {
                            drop(tx.send(Err(err.context(stop.marker()))).await);
                            return;
                        }
                        if is_gemini_model_not_found_error(&err) {
                            let _ = tx.send(Err(err.context(format!(
                                "Gemini could not serve selected model '{model}' for this account. Choose an available model with /model"
                            )))).await;
                            return;
                        }
                        if let Some(next_mode) = thinking_mode.downgrade_for_error(&model, &err_str)
                        {
                            jcode_base::logging::warn(&format!(
                                "Gemini rejected thinkingConfig ({thinking_mode:?}); retrying with {next_mode:?}"
                            ));
                            thinking_mode = next_mode;
                            continue;
                        }
                        // A tool schema `streamGenerateContent` rejects 400s
                        // every turn, so the provider is unusable until jcode
                        // ships a new keyword. Learn the rejected construct
                        // from the error, persist it, and retry this turn
                        // without it. See `jcode-schema-dialect`.
                        match provider
                            .retry_after_schema_rejection(
                                &err_str,
                                &state,
                                &model,
                                &messages,
                                &tools,
                                &system,
                                resume_session_id.as_deref(),
                                thinking_mode,
                            )
                            .await
                        {
                            Some(Ok(pair)) => break pair,
                            Some(Err(retry_err)) => {
                                let _ = tx.send(Err(visible_error(retry_err))).await;
                                return;
                            }
                            None => {
                                let _ = tx.send(Err(err)).await;
                                return;
                            }
                        }
                    }
                }
            };

            if tx
                .send(Ok(StreamEvent::ServingRoute {
                    model: model.clone(),
                    auth_method: match envelope {
                        GeminiSseEnvelope::DeveloperApi => jcode_provider_core::ServingAuth::ApiKey,
                        GeminiSseEnvelope::CodeAssist => jcode_provider_core::ServingAuth::Oauth,
                    },
                }))
                .await
                .is_err()
            {
                return;
            }
            let _ = tx
                .send(Ok(StreamEvent::ConnectionPhase {
                    phase: ConnectionPhase::Streaming,
                }))
                .await;

            if matches!(envelope, GeminiSseEnvelope::DeveloperApi) {
                *spend = AttemptUsage::new(
                    Some(UsageDestination::ApiKey("gemini".into())),
                    &model,
                    None,
                );
            }
            let result = consume_gemini_sse_stream(response, envelope, &tx, spend).await;
            if let Ok(GeminiStreamFinish::Completed { events }) = &result {
                for event in events {
                    spend.observe(event);
                }
            }
            if let Some(receipt) = spend.finish().await
                && tx.send(Ok(receipt)).await.is_err()
            {
                return;
            }
            let finish = match result {
                Ok(finish) => finish,
                Err(err) => {
                    let _ = tx.send(Err(err)).await;
                    return;
                }
            };

            match finish {
                GeminiStreamFinish::Completed { events } => {
                    for event in events {
                        let _ = tx.send(Ok(event)).await;
                    }
                }
                GeminiStreamFinish::RetryableEmpty {
                    finish_reason,
                    finish_message,
                    events,
                } => {
                    for event in events {
                        let _ = tx.send(Ok(event)).await;
                    }
                    let detail = finish_message
                        .as_deref()
                        .filter(|msg| !msg.trim().is_empty())
                        .map(|msg| format!(": {}", jcode_base::util::truncate_str(msg.trim(), 300)))
                        .unwrap_or_default();
                    let _ = tx
                        .send(Err(anyhow::anyhow!(
                            "Gemini returned no usable output (finish_reason={finish_reason}){detail}"
                        )))
                        .await;
                }
                GeminiStreamFinish::PseudoToolCall { events } => {
                    for event in events {
                        let _ = tx.send(Ok(event)).await;
                    }
                    let _ = tx
                        .send(Err(anyhow::anyhow!(
                            "Gemini returned an invalid pseudo-tool call"
                        )))
                        .await;
                }
                GeminiStreamFinish::Error { message, events } => {
                    for event in events {
                        let _ = tx.send(Ok(event)).await;
                    }
                    let _ = tx.send(Err(anyhow::anyhow!(message))).await;
                }
            }
        };
        tokio::spawn(async move {
            let mut spend = AttemptUsage::default();
            if jcode_provider_core::attempt_tracker::while_consumer_open(
                &owner,
                request(&mut spend),
            )
            .await
            .is_none()
            {
                // Cancellation can interrupt the HTTP reader after a real
                // snapshot. Settlement consumes the destination only once.
                spend.finish().await;
                jcode_base::logging::debug("Gemini stream consumer closed");
            }
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &'static str {
        "gemini"
    }

    fn model(&self) -> String {
        self.model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(gemini_auth::resolved_credential())
    }

    fn supports_image_input(&self) -> bool {
        true
    }

    fn supports_video_input(&self) -> bool {
        jcode_provider_gemini::model_supports_video_input(&self.model())
    }

    fn supports_deferred_tools(&self) -> bool {
        Self::native_deferred_route(&self.model())
    }

    fn set_model(&self, model: &str) -> Result<()> {
        // See `strip_own_model_prefix`: `--provider gemini` routes through this
        // runtime directly, so session restore hands it `gemini:<model>`.
        let trimmed = jcode_provider_core::strip_own_model_prefix(model, "gemini:");
        if trimmed.is_empty() {
            anyhow::bail!("Gemini model cannot be empty");
        }
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = trimmed.to_string();
        Ok(())
    }

    fn available_models(&self) -> Vec<&'static str> {
        AVAILABLE_MODELS.to_vec()
    }

    fn available_models_display(&self) -> Vec<String> {
        let (scope, _) = Self::auth_mode().catalog_endpoint();
        let discovered = self.cached_catalog(scope).models;
        if discovered.is_empty() {
            return vec![self.model()];
        }

        merge_gemini_model_lists(
            discovered
                .into_iter()
                .chain(std::iter::once(self.model()))
                .collect(),
        )
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.available_models_display()
    }

    fn model_routes(&self) -> Vec<jcode_provider_core::ModelRoute> {
        let api_method = gemini_auth::resolved_credential().gemini_api_method();
        self.available_models_display()
            .into_iter()
            .map(|model| jcode_provider_core::ModelRoute {
                catalog_metadata: None,
                model,
                provider: "Gemini".to_string(),
                api_method: api_method.to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .collect()
    }

    async fn prefetch_models(&self) -> Result<()> {
        self.refresh_available_models(false).await
    }

    async fn refresh_model_catalog(
        &self,
    ) -> Result<jcode_provider_core::ModelCatalogRefreshSummary> {
        let before_models = self.available_models_display();
        let before_routes = self.model_routes();
        self.refresh_available_models(true).await?;
        Ok(jcode_provider_core::summarize_model_catalog_refresh(
            before_models,
            self.available_models_display(),
            before_routes,
            self.model_routes(),
        ))
    }

    fn supports_compaction(&self) -> bool {
        // No native server-side compaction exists for this provider, so jcode's
        // own summary compaction is the only thing standing between a long
        // session and a hard context-limit rejection. Returning `false` here
        // disabled the entire compaction block in `Agent::messages_for_provider`
        // — including the emergency hard-compact and payload truncation at the
        // critical threshold — leaving these sessions with no safety net at all.
        true
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            client: self.client.clone(),
            model: Arc::new(RwLock::new(self.model())),
            state: self.state.clone(),
            fetched_models: self.fetched_models.clone(),
        })
    }

    async fn invalidate_credentials(&self) {
        let mut guard = self.state.lock().await;
        *guard = None;
    }
}
