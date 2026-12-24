// Purpose: Build OpenAI Responses input with base logging and expose tool and encrypted-content helpers.
// Invariants: The OpenAI crate owns conversion. Its log levels select the corresponding base logger.
// Outbound module/file tree:
// crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-provider-openai/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/agent_tests/native_compaction.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/native_compaction.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/cancelled_replay.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/opaque_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_budget_payloads.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix_fixture.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/responses_input.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/terminal_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/tool_schemas.rs
// ├── crates/jcode-provider-openai-runtime/src/response_request.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant.rs
// ├── crates/jcode-provider-openai-runtime/src/tenant_persistent_tests.rs
// └── crates/jcode-provider-openai-runtime/src/tenant_persistent_tests/rejection.rs

pub use jcode_provider_openai::{
    OPENAI_ENCRYPTED_CONTENT_SAFE_MAX_CHARS, build_tools, insert_additional_tools,
    is_openai_encrypted_content_too_large_error, openai_encrypted_content_fallback_summary,
    openai_encrypted_content_is_sendable,
};

use crate::message::Message as ChatMessage;
use jcode_provider_openai::OpenAiRequestLogLevel;
use serde_json::Value;

pub fn build_responses_input(messages: &[ChatMessage]) -> Vec<Value> {
    build_responses_input_for_route(messages, false, false)
}

pub fn build_responses_input_for_route(
    messages: &[ChatMessage],
    persistent: bool,
    video: bool,
) -> Vec<Value> {
    jcode_provider_openai::request::build_responses_input_with_media(
        messages,
        persistent,
        video,
        |level, message| match level {
            OpenAiRequestLogLevel::Info => crate::logging::info(message),
            OpenAiRequestLogLevel::Warn => crate::logging::warn(message),
        },
    )
}
