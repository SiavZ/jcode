// Purpose: Translate conversation blocks into Gemini content parts with image data, function results and optional tool guidance.
// Invariants: Keep supplied signatures verbatim, carry the latest signature forward and downgrade calls and results together when requested.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini/src/contents.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/history_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/interactions.rs
// ├── crates/jcode-provider-gemini-runtime/src/wire_tests.rs
// ├── crates/jcode-provider-gemini/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// └── crates/jcode-provider-gemini/src/stream/tests.rs
use jcode_message_types::{ContentBlock, Message, Role, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiContent {
    // Requests always set `role` (see `build_contents`), but `generateContent`
    // responses occasionally omit it on a candidate's `content` (observed on
    // Antigravity/Cloud Code Gemini-3 turns). The response-side value is never
    // read, so default it rather than failing the whole decode with
    // "missing field `role`".
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub parts: Vec<GeminiPart>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GeminiPart {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Whether this part contains model thought summaries rather than answer text.
    /// Returned when `generationConfig.thinkingConfig.includeThoughts` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_data: Option<InlineData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_call: Option<GeminiFunctionCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_response: Option<GeminiFunctionResponse>,
    /// Gemini 3 thought signature for this part. Must be replayed verbatim on
    /// the `functionCall` part in later turns or the Cloud Code backend rejects
    /// the request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

impl GeminiPart {
    pub fn is_thought(&self) -> bool {
        self.thought == Some(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineData {
    pub mime_type: String,
    pub data: String,
}

// The Gemini video MIME enum uses these container names rather than the
// aliases typically reported by local file pickers. The bytes are unchanged.
pub(crate) fn inline_mime_type(media_type: &str) -> &str {
    match media_type {
        "video/quicktime" => "video/mov",
        "video/x-msvideo" => "video/avi",
        "video/x-ms-wmv" => "video/wmv",
        other => other,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiFunctionCall {
    pub name: String,
    #[serde(default)]
    pub args: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeminiFunctionResponse {
    pub name: String,
    pub response: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

pub fn build_system_instruction(system: &str) -> Option<GeminiContent> {
    let trimmed = system.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(GeminiContent {
            role: "user".to_string(),
            parts: vec![GeminiPart {
                text: Some(trimmed.to_string()),
                ..Default::default()
            }],
        })
    }
}

/// Prevention guidance appended to the Gemini system prompt when tools are
/// advertised. Gemini-3 "thinking" models intermittently emit Python-style
/// pseudo-code (e.g. `print(default_api.read(...))`) instead of a clean
/// `functionCall`, which the backend rejects with `MALFORMED_FUNCTION_CALL` and
/// empty content. Explicitly forbidding code/namespaces measurably reduces that
/// failure mode at no latency cost (see the Gemini function-calling guidance and
/// field reports of this exact behavior).
const GEMINI_FUNCTION_CALL_GUARD: &str = "\n\n## Function calling\n\
     - When you call a tool, emit a native function call, not code. Never write \
     Python (or any language) that calls the tool, and never wrap a call in \
     print(...) or a code block.\n\
     - Use the function name exactly as defined. Do not prepend `default_api.` \
     or any other namespace to the function name.";

/// Build the Gemini `system_instruction`, appending [`GEMINI_FUNCTION_CALL_GUARD`]
/// when tools are advertised so the model is steered away from the
/// `MALFORMED_FUNCTION_CALL` pseudo-code failure mode.
pub fn build_system_instruction_with_tool_guard(
    system: &str,
    has_tools: bool,
) -> Option<GeminiContent> {
    if !has_tools {
        return build_system_instruction(system);
    }
    let mut combined = system.trim().to_string();
    combined.push_str(GEMINI_FUNCTION_CALL_GUARD);
    build_system_instruction(&combined)
}

pub fn build_contents(messages: &[Message]) -> Vec<GeminiContent> {
    build_contents_with_signature_policy(messages, SignaturePolicy::ReplayCarriedForward)
}

/// How [`build_contents_with_signature_policy`] handles Gemini-3 function-call
/// `thoughtSignature` replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignaturePolicy {
    /// Normal path: replay each call's own signature, carrying the most recent
    /// real signature forward onto calls that lack one.
    ReplayCarriedForward,
    /// Recovery path for a `missing a thought_signature` 400. The backend has
    /// told us it will not accept this history's function-call parts, so
    /// downgrade every tool call and tool result to plain text. This loses the
    /// structured form but keeps the conversation's *content*, turning a hard
    /// dead-end into a turn that completes.
    DowngradeToolCallsToText,
}

/// Whether a provider error body is the Cloud Code / Antigravity backend
/// rejecting a turn because its function calls lack a usable thought signature.
pub fn is_missing_thought_signature_error(message: &str) -> bool {
    let lowered = message.to_ascii_lowercase();
    lowered.contains("thought_signature") || lowered.contains("thoughtsignature")
}

pub fn build_contents_with_signature_policy(
    messages: &[Message],
    policy: SignaturePolicy,
) -> Vec<GeminiContent> {
    // Gemini-3 attaches an opaque `thoughtSignature` to function-call parts, and
    // the Cloud Code / Antigravity backend rejects an assistant turn whose
    // function calls are ALL unsigned with `Function call is missing a
    // thought_signature in functionCall parts` (HTTP 400, issue #339). This
    // happens because:
    //   * a parallel multi-call turn only signs its FIRST call (siblings persist
    //     unsigned), and
    //   * locally synthesized tool calls (batch sub-calls, manual tool use,
    //     auto-poke continuations, recovery) and pre-signature/imported sessions
    //     carry no signature at all.
    //
    // Live-verified backend rule: a turn is accepted as long as *at least one*
    // of its function calls carries a (valid) signature; a fully-unsigned turn
    // 400s. All calls in a session share the same opaque reasoning channel and
    // the backend accepts a previously-emitted signature replayed on later
    // calls, so we carry the most recent real signature forward across the whole
    // conversation onto any function call that lacks one. This keeps multi-call
    // turns and synthesized/imported histories replayable instead of hard-failing.
    let mut last_signature: Option<String> = None;
    messages
        .iter()
        .filter_map(|message| {
            let role = match message.role {
                Role::User => "user",
                Role::Assistant => "model",
            };
            let mut parts = Vec::new();
            for block in &message.content {
                match block {
                    ContentBlock::Text { text, .. } => {
                        parts.push(GeminiPart {
                            text: Some(text.clone()),
                            ..Default::default()
                        });
                    }
                    ContentBlock::Reasoning { .. }
                    | ContentBlock::ReasoningTrace { .. }
                    | ContentBlock::AnthropicThinking { .. }
                    | ContentBlock::OpenAIReasoning { .. } => {}
                    ContentBlock::ToolUse {
                        id,
                        name,
                        input,
                        thought_signature,
                    } => {
                        if policy == SignaturePolicy::DowngradeToolCallsToText {
                            // The backend rejected this history's function-call
                            // parts. Preserve the call as readable text so the
                            // model keeps its context instead of 400ing forever.
                            parts.push(GeminiPart {
                                text: Some(format!(
                                    "[previous tool call] {name}({})",
                                    ToolCall::input_as_object(input)
                                )),
                                ..Default::default()
                            });
                            continue;
                        }
                        let own_signature = thought_signature
                            .as_ref()
                            .filter(|sig| !sig.is_empty())
                            .cloned();
                        if own_signature.is_some() {
                            last_signature = own_signature.clone();
                        }
                        let signature = own_signature.or_else(|| last_signature.clone());
                        parts.push(GeminiPart {
                            function_call: Some(GeminiFunctionCall {
                                name: name.clone(),
                                args: ToolCall::input_as_object(input),
                                id: Some(id.clone()),
                            }),
                            thought_signature: signature,
                            ..Default::default()
                        });
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } => {
                        if policy == SignaturePolicy::DowngradeToolCallsToText {
                            // A `functionResponse` with no matching signed
                            // `functionCall` is also rejected, so downgrade it too.
                            let label = if is_error.unwrap_or(false) {
                                "previous tool error"
                            } else {
                                "previous tool result"
                            };
                            parts.push(GeminiPart {
                                text: Some(format!(
                                    "[{label}] {}: {content}",
                                    tool_name_from_tool_result(tool_use_id, messages)
                                )),
                                ..Default::default()
                            });
                            continue;
                        }
                        parts.push(GeminiPart {
                            function_response: Some(GeminiFunctionResponse {
                                name: tool_name_from_tool_result(tool_use_id, messages),
                                response: if is_error.unwrap_or(false) {
                                    json!({ "error": content })
                                } else {
                                    json!({ "content": content })
                                },
                                id: Some(tool_use_id.clone()),
                            }),
                            ..Default::default()
                        });
                    }
                    ContentBlock::Image { media_type, data }
                    | ContentBlock::Video { media_type, data } => {
                        parts.push(GeminiPart {
                            inline_data: Some(InlineData {
                                mime_type: inline_mime_type(media_type).to_string(),
                                data: data.clone(),
                            }),
                            ..Default::default()
                        });
                    }
                    ContentBlock::OpenAICompaction { .. }
                    | ContentBlock::ToolReference { .. }
                    | ContentBlock::ProviderNative { .. } => {}
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(GeminiContent {
                    role: role.to_string(),
                    parts,
                })
            }
        })
        .collect()
}

fn tool_name_from_tool_result(tool_use_id: &str, messages: &[Message]) -> String {
    for message in messages.iter().rev() {
        for block in &message.content {
            if let ContentBlock::ToolUse { id, name, .. } = block
                && id == tool_use_id
            {
                return name.clone();
            }
        }
    }
    "tool".to_string()
}
