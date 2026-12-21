// Purpose: Build chat or Responses payloads, record canonical input and start the event stream.
// Invariants: Apply user overrides last and verify the resulting model before starting a request.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib_cache_breakpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_catalog.rs
// ├── crates/jcode-provider-openrouter-runtime/src/opencode_go_request.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_canonical_input_tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/provider_routing.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_headers.rs
// ├── crates/jcode-provider-openrouter-runtime/src/request_options.rs
// ├── crates/jcode-provider-openrouter/src/request.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_canonical_input_tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
use super::opencode_go_request::model_uses_responses_api;
use super::openrouter_sse_stream::run_stream_with_retries;
use super::*;

fn canonical_input_parts(request: &Value) -> (&[Value], Option<&Value>, Option<&Value>, usize) {
    let items = request
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let system = items
        .first()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"));
    let tools = request.get("tools");
    let count = tools.and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    (items, system, tools, count)
}

impl OpenRouterProvider {
    pub(super) async fn complete_compatible(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        model: String,
    ) -> Result<EventStream> {
        let responses_api =
            model_uses_responses_api(&self.api_base, self.profile_id.as_deref(), &model);
        let reasoning_effort = self.current_reasoning_effort();
        let thinking_override = Self::thinking_override();
        // Moonshot's dedicated Kimi coding endpoint enables thinking server-side
        // by default and rejects any assistant tool-call message that lacks
        // `reasoning_content`, even though its model id (`kimi-for-coding`) is
        // not a moonshotai/kimi-k2 model and the profile runs without OpenRouter
        // provider features (issue #322). We must attach `reasoning_content` to
        // those messages, but must NOT add the OpenRouter-specific top-level
        // `thinking` field (the endpoint already manages thinking itself), so
        // this is kept separate from `thinking_enabled`.
        let kimi_coding_endpoint = self.is_kimi_coding_endpoint(&model);
        let thinking_enabled = thinking_override.or_else(|| {
            if Self::is_kimi_model(&model) {
                Some(true)
            } else {
                None
            }
        });
        // DeepSeek-family models served through a direct OpenAI-compatible
        // profile can run thinking mode server-side. Their follow-up requests
        // must replay the `reasoning_content` returned with an assistant tool
        // call even though the route has no OpenRouter provider features
        // (issue #815). Unlike Kimi, this only unlocks stored reasoning: it does
        // not synthesize the field when the prior turn did not return one.
        let direct_deepseek_model =
            !self.supports_provider_features && Self::model_is_deepseek_family(&model);
        let allow_reasoning =
            (self.supports_provider_features || kimi_coding_endpoint || direct_deepseek_model)
                && thinking_enabled != Some(false);
        let include_reasoning_content = thinking_enabled == Some(true)
            || (allow_reasoning && Self::is_kimi_model(&model))
            || kimi_coding_endpoint;

        // Some OpenAI-compatible providers (e.g. Mistral) strictly enforce the
        // OpenAI schema and reject the non-standard `reasoning_content` message
        // field and top-level `thinking` request field with a 422 error
        // ("Extra inputs are not permitted"). Suppress both for those endpoints
        // regardless of any thinking override (issue #261).
        let strict_openai_schema =
            Self::strict_openai_schema_endpoint(self.profile_id.as_deref(), &self.api_base);
        let allow_reasoning = allow_reasoning && !strict_openai_schema;
        let include_reasoning_content = include_reasoning_content && !strict_openai_schema;
        let allow_image_input = self.accepts_image_input();

        let mut effective_messages: Vec<Message> = messages.to_vec();
        let cache_supported = self.model_supports_cache(&model).await;
        let cache_control_added = if cache_supported {
            add_cache_breakpoint(&mut effective_messages)
        } else {
            false
        };

        let mut api_messages = jcode_provider_openrouter::request::build_chat_messages(
            &effective_messages,
            system,
            allow_reasoning,
            include_reasoning_content,
            allow_image_input,
        );

        // Kimi partial-mode thinking prefill (Moonshot partial mode): append a
        // final assistant message with `partial: true`, empty `content`, and the
        // configured seed in `reasoning_content`. The model continues the
        // seeded thinking instead of starting deliberation from scratch, so a
        // long-CoT model cannot re-derive a refusal from a clean slate. Opt-in
        // via named-profile `thinking_prefill` config or the
        // `JCODE_KIMI_THINKING_PREFILL` env/env-file value; Kimi models only
        // (or any model when the profile sets `thinking_prefill_non_kimi`),
        // suppressed on strict-schema endpoints.
        if let Some(seed) = self
            .thinking_prefill_seed
            .as_deref()
            .filter(|seed| !seed.trim().is_empty())
            && (Self::is_kimi_model(&model) || self.thinking_prefill_non_kimi)
            && !strict_openai_schema
        {
            let mut partial_message = serde_json::json!({
                "role": "assistant",
                "partial": true,
                "content": "",
                "reasoning_content": seed,
            });
            if let Some(name) = self
                .thinking_prefill_name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
            {
                partial_message["name"] = serde_json::json!(name);
            }
            api_messages.push(partial_message);
        }

        // Build tools in OpenAI format
        let api_tools: Vec<Value> = tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        // Prompt-visible. Approximate token cost for this field:
                        // t.description_token_estimate().
                        "description": t.description,
                        // Sanitized so bare `{"type":"object"}` MCP tool
                        // schemas do not 400 on strict endpoints (issue #446).
                        "parameters": jcode_provider_openrouter::request::sanitize_tool_parameters_schema(&t.input_schema),
                    }
                })
            })
            .collect();

        // Build request
        let mut request = serde_json::json!({
            "model": model,
            "messages": api_messages,
            "stream": true,
        });

        // Give the gateway and upstream a stable cache routing hint on every tool round.
        if is_a6api_api_base(&self.api_base) {
            request["prompt_cache_key"] = serde_json::json!(
                self.cache_session_id
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .as_deref()
                    .unwrap_or(&self.conversation_id)
            );
        }

        if !self.supports_provider_features {
            request["stream_options"] = serde_json::json!({
                "include_usage": true,
            });
        }

        if let Some(max_tokens) = self.max_tokens {
            request["max_tokens"] = serde_json::json!(max_tokens);
        }

        let sent_reasoning_config = reasoning_effort.as_deref().is_some_and(|effort| {
            let resolved =
                jcode_base::prompt::swarm_root_reasoning_effort(effort).unwrap_or(effort);
            self.apply_resolved_reasoning_effort(&mut request, resolved, strict_openai_schema)
        });

        if !api_tools.is_empty() {
            request["tools"] = serde_json::json!(api_tools);
            if self.profile_id.as_deref() != Some("fpt") && !self.api_base.contains("fptcloud.com")
            {
                request["tool_choice"] = serde_json::json!("auto");
            }
        }

        // Optional thinking override for OpenRouter (provider-specific).
        // Skip for strict OpenAI-schema endpoints (e.g. Mistral) which reject
        // the non-standard top-level `thinking` field with a 422 (issue #261).
        if let Some(enable) = thinking_enabled
            && !sent_reasoning_config
            && !strict_openai_schema
        {
            request["thinking"] = serde_json::json!({
                "type": if enable { "enabled" } else { "disabled" }
            });
        }

        // Add provider routing if configured and supported by backend.
        let mut provider_obj = None;
        if self.supports_provider_features {
            let routing = self.effective_routing(&model).await;
            if !routing.is_empty() {
                let mut obj = serde_json::json!({});
                if let Some(ref order) = routing.order {
                    obj["order"] = serde_json::json!(order);
                }
                if !routing.allow_fallbacks {
                    obj["allow_fallbacks"] = serde_json::json!(false);
                }
                if let Some(ref sort) = routing.sort {
                    obj["sort"] = serde_json::json!(sort);
                }
                if let Some(min_tp) = routing.preferred_min_throughput {
                    obj["preferred_min_throughput"] = serde_json::json!(min_tp);
                }
                if let Some(max_latency) = routing.preferred_max_latency {
                    obj["preferred_max_latency"] = serde_json::json!(max_latency);
                }
                if let Some(max_price) = routing.max_price {
                    obj["max_price"] = serde_json::json!(max_price);
                }
                if let Some(require_parameters) = routing.require_parameters {
                    obj["require_parameters"] = serde_json::json!(require_parameters);
                }
                provider_obj = Some(obj);
            }
        }

        if cache_control_added && self.supports_provider_features {
            let mut obj = provider_obj.unwrap_or_else(|| serde_json::json!({}));
            obj["require_parameters"] = serde_json::json!(true);
            provider_obj = Some(obj);
        }

        if let Some(obj) = provider_obj {
            request["provider"] = obj;
        }

        // Merge user-configured extra request-body fields last so they can
        // satisfy non-standard backend requirements (e.g. NVIDIA NIM
        // DeepSeek-V4 `chat_template_kwargs`) and intentionally override any
        // jcode-generated field with the same key (issue #341).
        if let Some(extra) = self.extra_body.as_ref()
            && let Some(request_obj) = request.as_object_mut()
        {
            for (key, value) in extra {
                request_obj.insert(key.clone(), value.clone());
            }
        }

        // OpenCode Go exposes a small model-specific subset through the
        // Responses API. Build that protocol after the generic chat request so
        // provider-only fields cannot leak into `/responses`; configured extra
        // body fields remain an intentional escape hatch and are merged last.
        if responses_api {
            request = super::opencode_go_request::build_request(
                &effective_messages,
                tools,
                system,
                &model,
                reasoning_effort.as_deref(),
                self.max_tokens,
                jcode_provider_openrouter::request::sanitize_tool_parameters_schema,
            );
            if let Some(extra) = self.extra_body.as_ref()
                && let Some(request_obj) = request.as_object_mut()
            {
                for (key, value) in extra {
                    request_obj.insert(key.clone(), value.clone());
                }
            }
        }

        let wire_model = request["model"].as_str().unwrap_or(&model);
        anyhow::ensure!(
            self.model_supports_chat(wire_model),
            "Model '{}' is not configured as chat-capable",
            wire_model
        );

        let (message_items, system_value, tools_value, tool_count) =
            canonical_input_parts(&request);
        jcode_provider_core::fingerprint::log_provider_canonical_input(
            if self.supports_provider_features {
                "openrouter"
            } else {
                "openai-compatible"
            },
            &model,
            if responses_api {
                "responses"
            } else {
                "chat_completions"
            },
            &request,
            message_items,
            system_value,
            tools_value,
            Some(tool_count),
            &[
                ("cache_supported", cache_supported.to_string()),
                ("cache_control_added", cache_control_added.to_string()),
                ("thinking_enabled", format!("{:?}", thinking_enabled)),
                (
                    "provider_features",
                    self.supports_provider_features.to_string(),
                ),
            ],
        );

        // OpenRouter uses HTTPS/SSE transport only
        jcode_base::logging::info("OpenRouter transport: HTTPS (SSE)");

        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(100);
        let client = self.client.clone();
        let api_base = self.api_base.clone();
        // Resolve credentials before spawning so a lost or revoked key is
        // returned to the caller instead of silently closing the stream.
        let auth = (self.auth)()?;
        let destination = self.usage_destination(&auth);
        let send_openrouter_headers = self.send_openrouter_headers;
        let conversation_id = self.conversation_id.clone();
        let request_for_retries = request;
        let model_for_stream = model.clone();
        let provider_pin = Arc::clone(&self.provider_pin);

        tokio::spawn(async move {
            if tx
                .send(Ok(StreamEvent::ConnectionType {
                    connection: "https/sse".to_string(),
                }))
                .await
                .is_err()
            {
                return;
            }
            run_stream_with_retries(
                client,
                api_base,
                auth,
                send_openrouter_headers,
                conversation_id,
                request_for_retries,
                false,
                tx,
                provider_pin,
                model_for_stream,
                responses_api,
                destination,
            )
            .await;
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}

#[cfg(test)]
#[path = "openrouter_canonical_input_tests.rs"]
mod canonical_input_tests;
