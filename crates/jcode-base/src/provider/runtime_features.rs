// Purpose: Expose selected image, tool, context and native task capabilities and drain pending notices.
// Invariants: Keep unsupported features disabled and take notices once. Native callbacks follow the active provider.
// Outbound module/file tree:
// crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/runtime_features.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// └── crates/jcode-base/src/provider/tests/runtime_delegation.rs
use super::*;

impl MultiProvider {
    pub(super) fn runtime_supports_image_input(&self) -> bool {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::Copilot => self
                .copilot_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::Gemini => self
                .gemini_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::Cursor => self
                .cursor_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::Bedrock => self
                .bedrock_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .map(|provider| provider.supports_image_input())
                .unwrap_or(false),
        }
    }

    pub(super) fn runtime_supports_deferred_tools(&self) -> bool {
        // Anthropic, OpenAI Responses, and the Gemini Developer API
        // Interactions path (tool retrieval) implement provider-native
        // deferred loading. Every other route receives an eager-only tool
        // list (see `complete_with_failover`).
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .is_some_and(|provider| provider.supports_deferred_tools()),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .is_some_and(|provider| provider.supports_deferred_tools()),
            ActiveProvider::Gemini => self
                .gemini_provider()
                .is_some_and(|provider| provider.supports_deferred_tools()),
            _ => false,
        }
    }

    pub(super) fn runtime_handles_tools_internally(&self) -> bool {
        match self.active_provider() {
            ActiveProvider::Claude => {
                // Direct API does NOT handle tools internally - jcode executes them
                false
            }
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.handles_tools_internally())
                .unwrap_or(false),
            ActiveProvider::Copilot => self
                .copilot_provider()
                .map(|o| o.handles_tools_internally())
                .unwrap_or(false),
            ActiveProvider::Antigravity => false,
            ActiveProvider::Gemini => false,
            ActiveProvider::Cursor => self
                .cursor_provider()
                .map(|o| o.handles_tools_internally())
                .unwrap_or(false),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|o| o.handles_tools_internally())
                .unwrap_or(false),
            ActiveProvider::Bedrock => false, // jcode executes Bedrock tool calls
            ActiveProvider::OpenRouter => false, // jcode executes tools
        }
    }

    pub(super) fn runtime_drain_startup_notices(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .startup_notices
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub(super) fn runtime_context_window(&self) -> usize {
        match self.active_provider() {
            ActiveProvider::Claude => {
                if let Some(anthropic) = self.anthropic_provider() {
                    anthropic.context_window()
                } else {
                    DEFAULT_CONTEXT_LIMIT
                }
            }
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::Copilot => self
                .copilot_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::Gemini => self
                .gemini_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::Cursor => self
                .cursor_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::Bedrock => self
                .bedrock_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .map(|o| o.context_window())
                .unwrap_or(DEFAULT_CONTEXT_LIMIT),
        }
    }

    pub(super) fn runtime_is_stale_wake(&self, text: &str) -> bool {
        match self.claude_code_provider() {
            Some(provider) if self.active_provider() == ActiveProvider::ClaudeCode => {
                provider.is_stale_wake(text)
            }
            _ => jcode_message_types::is_provider_wake(text),
        }
    }

    pub(super) fn runtime_native_result_sender(&self) -> Option<NativeToolResultSender> {
        match self.active_provider() {
            // Cursor's AgentService keeps its bidirectional stream open until
            // the MCP tool result is sent back over the same stream. Dropping
            // the sender here made every Cursor tool call hang after the tool
            // ran locally.
            ActiveProvider::Cursor => self
                .cursor_provider()
                .and_then(|provider| provider.native_result_sender()),
            // Claude Code calls jcode tools through its SDK MCP bridge and
            // waits for results on the runtime's channel.
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .and_then(|provider| provider.native_result_sender()),
            _ => None,
        }
    }
}
