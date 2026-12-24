// Purpose: Bound replayed compaction state and downgrade stored hosted searches that a request does not declare.
// Invariants: Stay below the provider size limit and keep the text summary of a downgraded search.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/request/replay.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/request/replay.rs
// └── crates/jcode-provider-openai/src/request.rs
use serde_json::Value;

/// OpenAI rejects `input[*].encrypted_content` strings above this size.
pub const OPENAI_ENCRYPTED_CONTENT_PROVIDER_MAX_CHARS: usize = 10_485_760;

/// Stay below the provider hard limit so JSON escaping/near-boundary changes do
/// not brick a session on the next replay.
pub const OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS: usize = 9_500_000;

pub fn openai_encrypted_content_is_sendable(encrypted_content: &str) -> bool {
    encrypted_content.len() <= OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS
}

pub fn openai_encrypted_content_fallback_summary(encrypted_content_len: usize) -> String {
    format!(
        "OpenAI native compaction state was discarded because its encrypted payload was {} chars, above Jcode's safe replay limit of {} chars (provider hard limit: {} chars). Earlier compacted details may be unavailable; use the recent visible messages and session search/tools if exact prior details are needed.",
        encrypted_content_len,
        OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS,
        OPENAI_ENCRYPTED_CONTENT_PROVIDER_MAX_CHARS,
    )
}

pub fn is_openai_encrypted_content_too_large_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("encrypted_content")
        && (lower.contains("string_above_max_length")
            || lower.contains("string too long")
            || lower.contains("maximum length")
            || lower.contains("large_string_param")
            || lower.contains("largestringparam"))
}

/// Replace stored hosted-search `web_search_call` items with their labelled
/// text summary. Used when the request does not declare the hosted
/// `web_search` tool (native search off, Codex model, custom gateway, Copilot,
/// compaction), so the request never carries hosted-tool history it does not
/// declare.
pub fn downgrade_web_search_calls(input: &mut [Value]) {
    use jcode_message_types::provider_native::{
        PROVIDER_NATIVE_OPENAI, provider_native_text_fallback,
    };
    for item in input.iter_mut() {
        if item.get("type").and_then(Value::as_str) != Some("web_search_call") {
            continue;
        }
        let text = provider_native_text_fallback(PROVIDER_NATIVE_OPENAI, item, None)
            .unwrap_or_else(|| "[web_search] (earlier provider-side search)".to_string());
        *item = serde_json::json!({
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": text }]
        });
    }
}
