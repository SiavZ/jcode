// Purpose: Represent conversation blocks, cache controls and streamed tool arguments for validation and replay.
// Invariants: Keep malformed nonempty arguments distinguishable from empty input and copy the thought signature into persisted tool use blocks.
// Outbound module/file tree:
// crates/jcode-message-types/src/blocks.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_spawn_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/comm_sync_summary_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text_fixtures.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text_legacy.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text_tests.rs
// ├── crates/jcode-message-types/src/content_capacity.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib_tests.rs
// ├── crates/jcode-message-types/src/message_hash_tests.rs
// ├── crates/jcode-message-types/src/message_metadata.rs
// ├── crates/jcode-message-types/src/message_metadata_tests.rs
// ├── crates/jcode-message-types/src/provider_native/items.rs
// ├── crates/jcode-message-types/src/provider_native/tests.rs
// ├── crates/jcode-message-types/src/shared_content.rs
// ├── crates/jcode-message-types/src/shared_content_bench_tests.rs
// ├── crates/jcode-message-types/src/tool_use_block_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/features.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-tui/src/tui/app/keyed_tool_tests.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/local/background.rs
// ├── crates/jcode-tui/src/tui/app/local/events.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history_dedup_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/stream.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reminder_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge/tests.rs
// ├── crates/jcode-tui/src/tui/app/swarm_hint.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/panel_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_catchup.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region/reasoning_integrity.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/skills_and_mcp.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/composer_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/voice_input/voice_history.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn/tool_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_memory.rs
// ├── crates/jcode-tui/src/tui/app/turn_prepared_turn.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── crates/jcode-tui/src/tui/app/turn_system_reminder.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image_tests/anchors.rs
// ├── crates/jcode-tui/src/tui/ui_input/batch_progress_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_batch_children.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tool_memory_cards.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/codemode_preview.rs
// ├── crates/jcode-tui/src/tui/ui_tests/expanded_diff.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare/reasoning_history.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare_additional_tests.rs
// └── crates/jcode-tui/src/tui/ui_tests/tool_activity_tests.rs
use crate::cache::CacheControl;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolCall {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub input: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<String>,
    /// Gemini 3 thought signature attached to this tool call, replayed on
    /// later turns so the Cloud Code backend accepts the function call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

/// Content block within a message
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cache_control: Option<CacheControl>,
    },
    /// Hidden reasoning content used for providers that require it (not displayed)
    Reasoning {
        text: String,
    },
    /// History-only reasoning trace. Captured purely so the model's thinking is
    /// preserved in the transcript for later recall/debugging. Unlike
    /// `Reasoning`/`AnthropicThinking`/`OpenAIReasoning`, this block is never
    /// replayed back to any provider, so it carries no token cost on later turns
    /// and cannot trigger provider-side "unsigned thinking" rejections.
    ReasoningTrace {
        text: String,
    },
    /// Anthropic signed thinking content. Anthropic requires the signature when
    /// replaying thinking blocks in future request context.
    AnthropicThinking {
        thinking: String,
        signature: String,
    },
    /// OpenAI Responses reasoning item. When `store=false`, OpenAI returns
    /// encrypted reasoning content so clients can replay reasoning state in
    /// future turns by sending the native reasoning item back in `input`.
    OpenAIReasoning {
        id: String,
        summary: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        encrypted_content: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<String>,
    },
    ToolUse {
        id: String,
        name: String,
        input: serde_json::Value,
        /// Gemini 3 "thought signature" for this function call. The Antigravity
        /// / Cloud Code backend requires the original signature to be replayed
        /// on the matching `functionCall` part in subsequent turns, otherwise it
        /// rejects the request ("Function call is missing a thought_signature").
        /// Empty/None for providers that do not use thought signatures.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_error: Option<bool>,
    },
    Image {
        media_type: String,
        data: String,
    },
    /// An original video, not an image or a path on the submitting machine.
    /// The data is standard base64, without a data URL prefix.
    Video {
        media_type: String,
        data: String,
    },
    /// Hidden OpenAI Responses compaction item used to preserve native
    /// compaction state across turns/saves when jcode explicitly triggers it.
    OpenAICompaction {
        encrypted_content: String,
    },
    /// Loads a deferred tool definition into the model's context at this
    /// point in the conversation, without touching the cached prompt prefix.
    ///
    /// Carried in the user message holding the `ToolResult` it belongs to
    /// (`tool_use_id`). Anthropic renders it as a `tool_reference` inside that
    /// tool_result; OpenAI Responses renders an `additional_tools` input item.
    /// Other providers ignore it.
    ToolReference {
        tool_use_id: String,
        tool_name: String,
    },
    /// Provider-native (server-side) tool item, stored verbatim.
    ///
    /// Examples: Anthropic `server_tool_use` / `web_search_tool_result`
    /// blocks, OpenAI Responses `web_search_call` items. These can carry
    /// encrypted payloads that the provider requires back unmodified on later
    /// turns, so jcode never rewrites `item`. Only the provider named by
    /// `provider` replays it; others ignore it. See [`crate::provider_native`].
    ProviderNative {
        provider: String,
        item: serde_json::Value,
    },
}

impl ContentBlock {
    /// The legacy `images` field on the wire carries MIME-tagged attachments.
    /// Split them here, before any thumbnailing or image normalization.
    pub fn attachment(media_type: String, data: String) -> Self {
        if media_type.starts_with("video/") {
            Self::Video { media_type, data }
        } else {
            Self::Image { media_type, data }
        }
    }
}

/// Sanitize a tool ID so it matches the pattern `^[a-zA-Z0-9_-]+$`.
///
/// Different providers generate tool IDs in different formats. When switching
/// from one provider to another mid-conversation, the historical tool IDs may
/// contain characters that the new provider rejects (e.g., dots in Copilot IDs
/// sent to Anthropic). This function replaces any invalid characters with
/// underscores.
pub fn sanitize_tool_id(id: &str) -> String {
    if id.is_empty() {
        return "unknown".to_string();
    }
    let sanitized: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "unknown".to_string()
    } else {
        sanitized
    }
}

impl ToolCall {
    /// Build the persisted [`ContentBlock::ToolUse`] for this call.
    ///
    /// Every turn loop stores its completed tool calls this way. Doing it by
    /// hand at each site is how `thought_signature` came to be dropped in three
    /// of four copies: the field was captured off the stream, then hardcoded to
    /// `None` when the assistant message was built, so Gemini-3 saw a
    /// fully-unsigned history on the next turn and rejected it with
    /// `Function call is missing a thought_signature in functionCall parts`.
    /// Keep the construction here so a new field cannot be silently lost again.
    pub fn to_tool_use_block(&self) -> ContentBlock {
        ContentBlock::ToolUse {
            id: self.id.clone(),
            name: self.name.clone(),
            input: self.input.clone(),
            thought_signature: self.thought_signature.clone(),
        }
    }

    pub fn normalize_input_to_object(input: serde_json::Value) -> serde_json::Value {
        match input {
            serde_json::Value::Object(_) => input,
            _ => serde_json::Value::Object(serde_json::Map::new()),
        }
    }

    pub fn input_as_object(input: &serde_json::Value) -> serde_json::Value {
        Self::normalize_input_to_object(input.clone())
    }

    pub fn parse_streamed_input_to_object(input: &str) -> serde_json::Value {
        let trimmed = input.trim();
        // No argument text at all is how providers stream a no-argument call.
        if trimmed.is_empty() {
            return serde_json::Value::Object(serde_json::Map::new());
        }

        // Keep explicit non-object arguments (`null`, numbers, arrays,
        // strings) and unparseable JSON as-is. Coercing them to `{}` ran the
        // tool with missing arguments and hid the malformed call from
        // `validation_error`, so the model never got a schema correction and
        // could repeat the same bad call indefinitely.
        serde_json::from_str::<serde_json::Value>(trimmed).unwrap_or(serde_json::Value::Null)
    }

    pub fn validation_error(&self) -> Option<String> {
        if self.name.trim().is_empty() {
            return Some("Invalid tool call: tool name must not be empty.".to_string());
        }

        if !self.input.is_object() {
            return Some(format!(
                "Invalid tool call for '{}': arguments must be a JSON object, got {}.",
                self.name,
                json_value_kind(&self.input)
            ));
        }

        None
    }

    pub fn intent_from_input(input: &serde_json::Value) -> Option<String> {
        input
            .get("intent")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|intent| !intent.is_empty())
            .map(ToString::to_string)
    }

    pub fn refresh_intent_from_input(&mut self) {
        self.intent = Self::intent_from_input(&self.input);
    }
}

fn json_value_kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}
