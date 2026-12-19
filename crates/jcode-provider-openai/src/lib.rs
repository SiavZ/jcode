// Purpose: Expose Responses request builders, event parsing and WebSocket health policies.
// Invariants: Keep request helpers available at both the crate root and the request module path.
// Outbound module/file tree:
// crates/jcode-provider-openai/src/lib.rs
// ├── crates/jcode-provider-openai/src/citations.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openai/src/stream.rs
// └── crates/jcode-provider-openai/src/websocket_health.rs
// Inbound consuming file tree:
// crates/jcode-provider-openai/src/lib.rs
// └── crates/jcode-base/src/provider/openai_request.rs
#![cfg_attr(not(test), deny(unsafe_code))]
mod citations;
pub mod request;
pub mod stream;
pub mod websocket_health;

pub use request::{
    OPENAI_ENCRYPTED_CONTENT_PROVIDER_MAX_CHARS, OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS,
    OpenAiRequestLogLevel, build_responses_input, build_responses_input_with_logger, build_tool,
    build_tools, downgrade_web_search_calls, insert_additional_tools,
    is_openai_encrypted_content_too_large_error, openai_encrypted_content_fallback_summary,
    openai_encrypted_content_is_sendable,
};
