// Purpose: Turn a chat usage object into one token usage event and refresh the observed cache pin.
// Invariants: Provider aliases for one cache count are alternatives, never added together.
// Outbound module/file tree:
// crates/jcode-provider-openrouter/src/stream/usage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openrouter/src/stream.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openrouter/src/stream/usage.rs
// └── crates/jcode-provider-openrouter/src/stream.rs
use super::OpenRouterStream;
use jcode_message_types::StreamEvent;
use serde_json::Value;
use std::time::Instant;

impl OpenRouterStream {
    pub(super) fn queue_usage(&mut self, parsed: &Value) {
        // Extract usage if present
        if let Some(usage) = parsed.get("usage") {
            let input_tokens = usage.get("prompt_tokens").and_then(|t| t.as_u64());
            let output_tokens = usage.get("completion_tokens").and_then(|t| t.as_u64());

            // OpenRouter returns cached tokens in various formats depending on provider:
            // - "cached_tokens" (OpenRouter's unified field)
            // - "prompt_tokens_details.cached_tokens" (OpenAI-style)
            // - "cache_read_input_tokens" (Anthropic-style, passed through)
            let cache_read_input_tokens = usage
                .get("cached_tokens")
                .and_then(|t| t.as_u64())
                .or_else(|| {
                    usage
                        .get("prompt_tokens_details")
                        .and_then(|d| d.get("cached_tokens"))
                        .and_then(|t| t.as_u64())
                })
                .or_else(|| {
                    usage
                        .get("cache_read_input_tokens")
                        .and_then(|t| t.as_u64())
                });

            // These are aliases, not independent writes. OpenRouter's
            // prompt total includes the nested cache write subset.
            let cache_creation_input_tokens = usage
                .get("cache_creation_input_tokens")
                .and_then(Value::as_u64)
                .or_else(|| {
                    usage
                        .pointer("/prompt_tokens_details/cache_write_tokens")
                        .and_then(Value::as_u64)
                })
                .or_else(|| usage.get("cache_write_tokens").and_then(Value::as_u64));

            // Refresh cache pin when we see cache activity
            if (cache_read_input_tokens.is_some() || cache_creation_input_tokens.is_some())
                && let Some(provider) = parsed.get("provider").and_then(|p| p.as_str())
            {
                self.refresh_cache_pin(provider);
            }

            if input_tokens.is_some()
                || output_tokens.is_some()
                || cache_read_input_tokens.is_some()
                || cache_creation_input_tokens.is_some()
            {
                self.pending.push_back(StreamEvent::TokenUsage {
                    input_tokens,
                    output_tokens,
                    cache_read_input_tokens,
                    cache_creation_input_tokens,
                });
            }
        }
    }

    fn refresh_cache_pin(&mut self, provider: &str) {
        let mut pin = self
            .provider_pin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = pin.as_mut()
            && existing.model == self.model
            && existing.provider == provider
        {
            existing.last_cache_read = Some(Instant::now());
        }
    }
}
