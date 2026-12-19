// Purpose: Expose shared fallback, activity and cooldown policy to OpenAI transports.
// Invariants: The runtime and its tests use the same provider health implementation.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// └── crates/jcode-provider-openai/src/websocket_health.rs
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_prewarm_request.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/transport_activity.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/transport_runtime.rs

pub(super) use jcode_provider_openai::websocket_health::{
    WEBSOCKET_FALLBACK_NOTICE, WEBSOCKET_FIRST_EVENT_TIMEOUT_SECS,
    classify_websocket_fallback_reason, is_stream_activity_event, record_websocket_fallback,
    record_websocket_success, summarize_websocket_fallback_reason, websocket_activity_timeout_kind,
    websocket_cooldown_remaining, websocket_next_activity_timeout_secs_with_completion,
};

#[cfg(test)]
pub(super) use jcode_provider_openai::websocket_health::{
    WEBSOCKET_MODEL_COOLDOWN_BASE_SECS, WEBSOCKET_MODEL_COOLDOWN_MAX_SECS, WebsocketFallbackReason,
    clear_websocket_cooldown, is_websocket_activity_payload, is_websocket_first_activity_payload,
    normalize_transport_model, set_websocket_cooldown, websocket_cooldown_for_streak,
    websocket_next_activity_timeout_secs, websocket_remaining_timeout_secs,
};
