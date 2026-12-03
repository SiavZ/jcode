use crate::{ContentBlock, Message, Provider, Role, StreamEvent};
use anyhow::Result;

/// Drive `Provider::complete` for a single user prompt and collect the text and
/// provider-reported usage.
pub async fn collect_simple_completion<P: Provider + ?Sized>(
    provider: &P,
    prompt: &str,
    system: &str,
) -> Result<(String, SimpleCompletionUsage)> {
    use futures::StreamExt;

    let messages = vec![Message {
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: prompt.to_string(),
            cache_control: None,
        }]
        .into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    // Cache counter semantics belong to the API transport, not the reseller
    // or compute backend named by an UpstreamProvider event.
    let provider_name = provider.name().to_string();
    let model = provider.model();
    let response = provider.complete(&messages, &[], system, None).await?;
    let mut result = String::new();
    let mut usage = SimpleCompletionUsage {
        requested_model: Some(model.clone()),
        ..Default::default()
    };
    tokio::pin!(response);

    while let Some(event) = response.next().await {
        match event {
            Ok(StreamEvent::TextDelta(text)) => result.push_str(&text),
            Ok(StreamEvent::TextSuffixReplace { old_text, new_text }) => {
                jcode_message_types::replace_text_suffix(&mut result, &old_text, &new_text);
            }
            Ok(StreamEvent::TokenUsage {
                input_tokens,
                output_tokens,
                cache_read_input_tokens,
                cache_creation_input_tokens,
            }) => {
                usage.observe(
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                );
            }
            Ok(StreamEvent::ResolvedModel { model }) => {
                if let Some(model) = nonempty_response_model(Some(&model)) {
                    usage.resolved_model = Some(model.to_owned());
                }
            }
            Ok(StreamEvent::RetryRollback { .. }) => {
                result.clear();
                usage = SimpleCompletionUsage {
                    requested_model: Some(model.clone()),
                    ..Default::default()
                };
            }
            Ok(StreamEvent::UpstreamProvider { .. }) => {}
            Ok(StreamEvent::MessageEnd { stop_reason })
                if is_guardrail_stop_reason(stop_reason.as_deref()) =>
            {
                // A refusal or content-filter stop is not a usable answer. Callers
                // such as compaction would otherwise persist the refusal text as
                // if it were real output (issue #2089).
                return Err(SimpleCompletionError {
                    usage,
                    provider: provider_name,
                    model,
                    source: anyhow::anyhow!(
                        "simple completion stopped by provider guardrail (stop_reason={})",
                        stop_reason.as_deref().unwrap_or("")
                    ),
                }
                .into());
            }
            Ok(StreamEvent::Error { message, .. }) => {
                return Err(SimpleCompletionError {
                    usage,
                    provider: provider_name,
                    model,
                    source: anyhow::anyhow!(message),
                }
                .into());
            }
            Ok(_) => {}
            Err(source) => {
                return Err(SimpleCompletionError {
                    usage,
                    provider: provider_name,
                    model,
                    source,
                }
                .into());
            }
        }
    }

    Ok((result, usage))
}

/// True when a provider stop reason is a model-side refusal, safety, or
/// content-filter stop rather than a normal end of turn or truncation.
pub fn is_guardrail_stop_reason(stop_reason: Option<&str>) -> bool {
    let Some(reason) = stop_reason else {
        return false;
    };
    let reason = reason.trim().to_ascii_lowercase();
    matches!(reason.as_str(), "refusal" | "content_filter" | "safety")
        || reason.contains("guardrail")
        || reason.contains("policy_violation")
}

/// Failed simple completion with the usage already observed before failure.
/// Dropping the completion future (for example on timeout) cannot return this
/// snapshot. Cancellation accounting requires a separate observer lifecycle.
#[derive(Debug)]
pub struct SimpleCompletionError {
    pub usage: SimpleCompletionUsage,
    /// Request API transport, retained for correct usage/cache normalization.
    /// This is not the upstream compute vendor returned by a gateway.
    pub provider: String,
    pub model: String,
    source: anyhow::Error,
}

impl SimpleCompletionError {
    pub fn new(
        source: anyhow::Error,
        usage: SimpleCompletionUsage,
        provider: String,
        model: String,
    ) -> Self {
        Self {
            usage,
            provider,
            model,
            source,
        }
    }
}

impl std::fmt::Display for SimpleCompletionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for SimpleCompletionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Provider-reported usage for a non-agent completion.
///
/// Streams may report usage more than once (for example a start event with
/// input tokens and a final event with output tokens). Each field keeps the
/// latest value reported, matching how the agent turn loop treats repeated
/// `TokenUsage` events (they are cumulative snapshots, not deltas).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimpleCompletionUsage {
    /// Model requested before the call, including private routing aliases.
    pub requested_model: Option<String>,
    /// Actual model explicitly reported by this response, never inferred.
    pub resolved_model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
}

/// Normalize optional response metadata without falling back to a configured ID.
pub fn nonempty_response_model(model: Option<&str>) -> Option<&str> {
    model.map(str::trim).filter(|model| !model.is_empty())
}

impl SimpleCompletionUsage {
    pub fn observe(
        &mut self,
        input: Option<u64>,
        output: Option<u64>,
        cache_read: Option<u64>,
        cache_creation: Option<u64>,
    ) {
        if input.is_some() {
            self.input_tokens = input;
        }
        if output.is_some() {
            self.output_tokens = output;
        }
        if cache_read.is_some() {
            self.cache_read_input_tokens = cache_read;
        }
        if cache_creation.is_some() {
            self.cache_creation_input_tokens = cache_creation;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.cache_read_input_tokens.is_none()
            && self.cache_creation_input_tokens.is_none()
    }
}
