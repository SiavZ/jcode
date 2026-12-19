// Purpose: Select native tool retrieval for eligible API-key requests and deliver stateless interaction results as stream events.
// Invariants: Replay native history on the Interactions route and reject failed, cancelled or output-free responses before emitting completion.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-gemini/src/interactions.rs
// ├── external: anyhow [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// └── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
use super::*;
use jcode_provider_gemini::interactions::{
    InteractionEvent, PROVIDER_NATIVE_GEMINI, interaction_events,
};

/// Deferred definitions need Interactions tool retrieval, and history holding
/// replay-only Interactions steps must keep using it so their signatures are
/// sent back unchanged.
pub(super) fn uses_interactions(messages: &[Message], tools: &[ToolDefinition]) -> bool {
    tools.iter().any(|tool| tool.defer_loading)
        || messages.iter().flat_map(|m| m.content.iter()).any(|block| {
            matches!(
                block,
                jcode_message_types::ContentBlock::ProviderNative { provider, .. }
                    if provider == PROVIDER_NATIVE_GEMINI
            )
        })
}

pub(super) async fn stream_interaction(
    provider: &GeminiProvider,
    tx: &mpsc::Sender<Result<StreamEvent>>,
    api_key: &str,
    model: &str,
    messages: &[Message],
    tools: &[ToolDefinition],
    system: &str,
) {
    let response = provider
        .create_interaction(api_key, model, messages, tools, system)
        .await;
    if emit_interaction(tx, response).await.is_err() {
        jcode_base::logging::debug("Gemini interaction receiver closed");
    }
}

async fn emit_interaction(
    tx: &mpsc::Sender<Result<StreamEvent>>,
    response: Result<jcode_provider_gemini::interactions::InteractionResponse>,
) -> Result<(), mpsc::error::SendError<Result<StreamEvent>>> {
    let response = match response {
        Ok(response) => response,
        Err(err) => return tx.send(Err(err)).await,
    };
    tx.send(Ok(StreamEvent::ConnectionPhase {
        phase: ConnectionPhase::Streaming,
    }))
    .await?;
    if let Some(usage) = response.usage.as_ref() {
        tx.send(Ok(StreamEvent::TokenUsage {
            input_tokens: usage.total_input_tokens,
            output_tokens: usage.total_output_tokens,
            cache_read_input_tokens: usage.total_cached_tokens,
            cache_creation_input_tokens: None,
        }))
        .await?;
    }
    let status = response.status.as_deref().unwrap_or("");
    if matches!(status, "failed" | "cancelled") {
        let detail = response
            .errors
            .as_ref()
            .map_or_else(String::new, |errors| format!(": {errors}"));
        return tx
            .send(Err(anyhow::anyhow!("Gemini interaction {status}{detail}")))
            .await;
    }
    let events = interaction_events(&response);
    let produced_output = events.iter().any(|event| {
        matches!(
            event,
            InteractionEvent::Text(_) | InteractionEvent::FunctionCall { .. }
        )
    });
    if !produced_output {
        return tx
            .send(Err(anyhow::anyhow!(
                "Gemini interaction returned no usable output (status={status})"
            )))
            .await;
    }
    for event in events {
        match event {
            InteractionEvent::Text(text) => {
                tx.send(Ok(StreamEvent::TextDelta(text))).await?;
            }
            InteractionEvent::Thinking(text) => {
                tx.send(Ok(StreamEvent::ThinkingStart)).await?;
                tx.send(Ok(StreamEvent::ThinkingDelta(text))).await?;
                tx.send(Ok(StreamEvent::ThinkingEnd)).await?;
                tx.send(Ok(StreamEvent::ThinkingDone { duration_secs: 0.0 }))
                    .await?;
            }
            InteractionEvent::Native(item) => {
                tx.send(Ok(StreamEvent::ProviderNative {
                    provider: PROVIDER_NATIVE_GEMINI.to_string(),
                    item,
                }))
                .await?;
            }
            InteractionEvent::FunctionCall {
                id,
                name,
                arguments,
                signature,
            } => {
                let raw_id = if id.is_empty() {
                    Uuid::new_v4().to_string()
                } else {
                    id
                };
                tx.send(Ok(StreamEvent::ToolUseStart {
                    id: jcode_message_types::sanitize_tool_id(&raw_id),
                    name,
                }))
                .await?;
                tx.send(Ok(StreamEvent::ToolInputDelta(arguments.to_string())))
                    .await?;
                tx.send(Ok(StreamEvent::ToolUseEnd)).await?;
                if let Some(signature) = signature {
                    tx.send(Ok(StreamEvent::ToolUseSignature(signature)))
                        .await?;
                }
            }
        }
    }
    tx.send(Ok(StreamEvent::MessageEnd {
        stop_reason: Some(status.to_owned()),
    }))
    .await
}

impl GeminiProvider {
    /// Whether the active route can use Interactions tool retrieval: an
    /// official Developer API key (Code Assist OAuth has no Interactions
    /// endpoint) and a model that supports `defer_loading`.
    pub(super) fn native_deferred_route(model: &str) -> bool {
        matches!(Self::auth_mode(), GeminiAuthMode::ApiKey(_))
            && jcode_provider_gemini::interactions::model_supports_tool_retrieval(model)
    }

    /// Stateless `POST /interactions` call used when deferred tools are
    /// present. See `jcode_provider_gemini::interactions`.
    async fn create_interaction(
        &self,
        api_key: &str,
        model: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
    ) -> Result<jcode_provider_gemini::interactions::InteractionResponse> {
        let system_instruction =
            build_system_instruction_with_tool_guard(system, !tools.is_empty())
                .and_then(|content| content.parts.into_iter().find_map(|part| part.text));
        let body = jcode_provider_gemini::interactions::build_interaction_request(
            model,
            messages,
            tools,
            system_instruction,
        );
        let url = format!("{}/interactions", Self::developer_api_base_url());
        self.post_json_api_key(&url, api_key, &body, "interactions")
            .await
            .context("Gemini interactions request failed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_receiver_stops_interaction_at_first_event() {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let result = runtime.block_on(emit_interaction(&tx, Ok(Default::default())));
        assert!(matches!(
            result,
            Err(mpsc::error::SendError(Ok(StreamEvent::ConnectionPhase {
                phase: ConnectionPhase::Streaming,
            })))
        ));
    }
}
