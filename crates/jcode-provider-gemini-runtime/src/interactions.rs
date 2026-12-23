// Purpose: Select native tool retrieval for eligible API-key requests and deliver stateless interaction results as stream events.
// Invariants: Replay native history on the Interactions route and reject failed, cancelled or output-free responses before emitting completion.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/interaction_tests.rs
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
use super::provider_impl::visible_error;
use super::*;
use jcode_base::provider_activity::{ResponseUsage, UsageDestination};
use jcode_provider_gemini::interactions::{
    InteractionEvent, InteractionResponse, PROVIDER_NATIVE_GEMINI, interaction_events,
};

#[cfg(test)]
#[path = "interaction_tests.rs"]
mod interaction_tests;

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
    let response = match provider
        .create_interaction(api_key, model, messages, tools, system)
        .await
    {
        Ok(response) => response,
        Err(err) => {
            if tx.send(Err(visible_error(err))).await.is_err() {
                jcode_base::logging::debug(
                    "Gemini interaction receiver closed before error delivery",
                );
            }
            return;
        }
    };
    emit_interaction_response(tx, model, response).await;
}

async fn emit_interaction_response(
    tx: &mpsc::Sender<Result<StreamEvent>>,
    model: &str,
    response: InteractionResponse,
) {
    if emit_interaction(tx, model, response).await.is_err() {
        jcode_base::logging::debug("Gemini interaction receiver closed");
    }
}

async fn emit_interaction(
    tx: &mpsc::Sender<Result<StreamEvent>>,
    model: &str,
    response: InteractionResponse,
) -> Result<(), mpsc::error::SendError<Result<StreamEvent>>> {
    let status = response.status.as_deref().unwrap_or("");
    let failed = matches!(status, "failed" | "cancelled");
    let served = response
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // The full response is already here. Start the provider ledger write before
    // any send can be cancelled by a closed consumer, even for failed attempts.
    let receipt = if response.usage.is_some() || !failed {
        let usage = response.usage.as_ref();
        UsageDestination::ApiKey("gemini".into())
            .record(
                served.unwrap_or(model),
                None,
                ResponseUsage {
                    input: usage.and_then(|u| u.total_input_tokens),
                    output: usage.and_then(|u| u.total_output_tokens),
                    read: usage.and_then(|u| u.total_cached_tokens),
                    ..Default::default()
                },
            )
            .await
    } else {
        None
    };
    tx.send(Ok(StreamEvent::ConnectionPhase {
        phase: ConnectionPhase::Streaming,
    }))
    .await?;
    let events = if failed {
        Vec::new()
    } else {
        interaction_events(&response)
    };
    let produced_output = events.iter().any(|event| {
        matches!(
            event,
            InteractionEvent::Text(_) | InteractionEvent::FunctionCall { .. }
        )
    });
    // A serving route resets downstream attempt measurements. Announce it
    // before evidence for an accepted response, never for an unusable one.
    if produced_output {
        tx.send(Ok(StreamEvent::ServingRoute {
            model: model.to_owned(),
            auth_method: jcode_provider_core::ServingAuth::ApiKey,
        }))
        .await?;
    }
    if let Some(receipt) = receipt {
        tx.send(Ok(receipt)).await?;
    }
    if let Some(model) = served {
        tx.send(Ok(StreamEvent::ResolvedModel {
            model: model.to_owned(),
        }))
        .await?;
    }
    if let Some(usage) = response.usage.as_ref() {
        tx.send(Ok(StreamEvent::TokenUsage {
            input_tokens: usage.total_input_tokens,
            output_tokens: usage.total_output_tokens,
            cache_read_input_tokens: usage.total_cached_tokens,
            cache_creation_input_tokens: None,
        }))
        .await?;
    }
    if failed {
        let detail = response
            .errors
            .as_ref()
            .map_or_else(String::new, |errors| format!(": {errors}"));
        return tx
            .send(Err(anyhow::anyhow!("Gemini interaction {status}{detail}")))
            .await;
    }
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
        // A failed response without usage records no receipt, so this test
        // never writes the real ledger; interaction_tests covers settlement.
        let response = InteractionResponse {
            status: Some("failed".into()),
            ..Default::default()
        };
        let result = runtime.block_on(emit_interaction(&tx, "model", response));
        assert!(matches!(
            result,
            Err(mpsc::error::SendError(Ok(StreamEvent::ConnectionPhase {
                phase: ConnectionPhase::Streaming,
            })))
        ));
    }
}
