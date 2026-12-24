// Purpose: Expose the shared Responses stream and event parser to the transport implementations.
// Invariants: Direct output-item handling is imported only for parser fixtures.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai/stream.rs
// └── crates/jcode-provider-openai/src/stream.rs
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai/stream.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation_response.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/parsing_tools.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/tool_schemas.rs
// └── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs

pub(super) use jcode_provider_openai::stream::{
    OpenAIResponsesStream, parse_openai_response_event,
};

#[cfg(test)]
pub(super) use jcode_provider_openai::stream::handle_openai_output_item;
