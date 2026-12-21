// Purpose: Build Azure Responses requests with the final named-model capability guard.
// Invariants: Validate the merged deployment before resolving credentials or spawning the stream.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/model_capabilities.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream.rs
// ├── crates/jcode-provider-openrouter-runtime/src/reasoning.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/azure_responses.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_provider_impl.rs
//! Build Azure Responses requests with the final named-model capability guard.
use super::*;
use crate::openrouter_sse_stream::run_stream_with_retries;
impl OpenRouterProvider {
    pub(super) async fn complete_azure_responses(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
    ) -> Result<EventStream> {
        use jcode_provider_openai::request::{
            build_responses_input, build_tools, downgrade_web_search_calls, insert_additional_tools,
        };

        let model = self.model.read().await.clone();
        let mut input = build_responses_input(messages);
        insert_additional_tools(&mut input, messages, tools);
        downgrade_web_search_calls(&mut input);
        let api_tools = build_tools(tools);
        let mut request = serde_json::json!({
            "model": model,
            "instructions": system,
            "input": input,
            "tools": api_tools,
            "stream": true,
            "store": false,
            "include": ["reasoning.encrypted_content"],
        });
        if !api_tools.is_empty() {
            request["tool_choice"] = serde_json::json!("auto");
        }
        if let Some(max_tokens) = self.max_tokens {
            request["max_output_tokens"] = serde_json::json!(max_tokens);
        }
        if let Some(effort) = self.current_reasoning_effort() {
            let effort =
                jcode_base::prompt::swarm_root_reasoning_effort(&effort).unwrap_or(effort.as_str());
            request["reasoning"] = serde_json::json!({"effort": effort});
        }
        if let Some(extra) = self.extra_body.as_ref()
            && let Some(request_obj) = request.as_object_mut()
        {
            for (key, value) in extra {
                request_obj.insert(key.clone(), value.clone());
            }
        }

        let wire_model = request["model"].as_str().unwrap_or(&model);
        anyhow::ensure!(
            self.model_supports_chat(wire_model),
            "Model '{}' is not configured as chat-capable",
            wire_model
        );

        jcode_provider_core::fingerprint::log_provider_canonical_input(
            "azure-openai",
            &model,
            "openai_responses_full",
            &request,
            &input,
            request.get("instructions"),
            request.get("tools"),
            Some(api_tools.len()),
            &[],
        );
        let auth = (self.auth)()?;
        let destination = self.usage_destination(&auth);
        let (tx, rx) = mpsc::channel::<Result<StreamEvent>>(100);
        let client = self.client.clone();
        let api_base = self.api_base.clone();
        let conversation_id = self.conversation_id.clone();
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
                false,
                conversation_id,
                request,
                true,
                tx,
                provider_pin,
                model,
                false,
                destination,
            )
            .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}
