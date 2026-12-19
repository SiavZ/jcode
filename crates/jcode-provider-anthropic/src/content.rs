// Purpose: Translate stored blocks and recover rejected native search replay as readable text.
// Invariants: Pair native displays with their inputs, keep image labels with results and sanitize tool IDs consistently.
// Outbound module/file tree:
// crates/jcode-provider-anthropic/src/content.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic/src/content.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/native_display_probe.rs
// └── crates/jcode-provider-anthropic/src/native_web_search_repair_tests.rs
use super::*;

/// True when Anthropic rejected replayed server tool payloads, e.g.
/// "Invalid `encrypted_content` in `search_result` block". This happens when
/// history produced under one account (or org) is sent from another, such as a
/// forked session or an account switch.
pub fn is_invalid_native_replay_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("encrypted_content")
        && (error.contains("invalid") || error.contains("search_result"))
}

/// Replace every replayed server tool block in `messages` with its plain-text
/// summary. Used to recover from [`is_invalid_native_replay_error`]. Returns
/// true when anything changed.
pub fn downgrade_native_replay(messages: &mut [ApiMessage]) -> bool {
    use jcode_message_types::provider_native;
    let mut changed = false;
    for message in messages.iter_mut() {
        let mut call_inputs: std::collections::HashMap<String, Value> =
            std::collections::HashMap::new();
        let mut out = Vec::with_capacity(message.content.len());
        for block in message.content.drain(..) {
            let ApiContentBlock::Raw(item) = &block else {
                out.push(block);
                continue;
            };
            changed = true;
            let provider = provider_native::PROVIDER_NATIVE_ANTHROPIC;
            let mut display = provider_native::provider_native_display(provider, item);
            if let Some(display) = &mut display
                && display.output.is_none()
                && let Some(input) = display.input.take()
            {
                call_inputs.insert(display.id.clone(), input);
            }
            if let Some(display) = &display
                && let Some(text) = provider_native::provider_native_display_text_fallback(
                    display,
                    call_inputs.get(&display.id),
                )
            {
                out.push(ApiContentBlock::Text {
                    text,
                    cache_control: None,
                });
            }
        }
        if out.is_empty() {
            out.push(ApiContentBlock::Text {
                text: "[earlier provider-side search]".to_string(),
                cache_control: None,
            });
        }
        message.content = out;
    }
    changed
}

/// Convert our ContentBlock to Anthropic API format
pub fn format_content_blocks(blocks: &[ContentBlock], is_oauth: bool) -> Vec<ApiContentBlock> {
    format_content_blocks_with_native(blocks, is_oauth, false)
}

/// See [`format_messages_with_native`] for the meaning of `native_replay`.
pub fn format_content_blocks_with_native(
    blocks: &[ContentBlock],
    is_oauth: bool,
    native_replay: bool,
) -> Vec<ApiContentBlock> {
    let mut result: Vec<ApiContentBlock> = Vec::new();
    // Inputs of server tool calls seen so far, so a downgraded result can name
    // the query that produced it. Raw replay inputs borrow the source blocks,
    // while synthesized cross-provider inputs stay owned by this local map.
    let mut native_call_inputs: std::collections::HashMap<String, std::borrow::Cow<'_, Value>> =
        std::collections::HashMap::new();
    for block in blocks {
        match block {
            ContentBlock::ProviderNative { provider, item } => {
                use jcode_message_types::provider_native;
                // Replay raw blocks without constructing discarded result summaries.
                // Call starts must still update the shared same-id map, including
                // collisions with later cross-provider items.
                let replay = native_replay
                    && provider == provider_native::PROVIDER_NATIVE_ANTHROPIC
                    && item
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(provider_native::is_anthropic_server_tool_block);
                if replay {
                    if item.get("type").and_then(Value::as_str) == Some("server_tool_use")
                        && let Some(id) = item.get("id").and_then(Value::as_str)
                    {
                        native_call_inputs.insert(
                            id.to_string(),
                            std::borrow::Cow::Borrowed(item.get("input").unwrap_or(&Value::Null)),
                        );
                    }
                    result.push(ApiContentBlock::Raw(item.clone()));
                    continue;
                }
                let mut display = provider_native::provider_native_display(provider, item);
                if let Some(display) = &mut display
                    && display.output.is_none()
                    && let Some(input) = display.input.take()
                {
                    native_call_inputs.insert(
                        std::mem::take(&mut display.id),
                        std::borrow::Cow::Owned(input),
                    );
                    // A call start has no fallback output. Its id and input can
                    // move into the map instead of cloning an otherwise unused id.
                    continue;
                }
                if let Some(display) = &display
                    && let Some(text) = provider_native::provider_native_display_text_fallback(
                        display,
                        native_call_inputs
                            .get(&display.id)
                            .map(|input| input.as_ref()),
                    )
                {
                    result.push(ApiContentBlock::Text {
                        text,
                        cache_control: None,
                    });
                }
            }
            ContentBlock::Text { text, .. } => {
                // A text block that immediately follows an image-bearing tool_result is the
                // "[Attached image associated with the preceding tool result: ...]" label
                // emitted alongside image tool outputs. The Anthropic API requires every
                // tool_result for a parallel tool-call turn to be contiguous in the next user
                // message; a sibling text block wedged between tool_results makes the API
                // report later tool_use ids as missing their tool_result. Fold the label into
                // the tool_result's content blocks so the tool_results stay contiguous.
                if let Some(ApiContentBlock::ToolResult {
                    content: ToolResultContent::Blocks(blocks),
                    ..
                }) = result.last_mut()
                    && blocks
                        .iter()
                        .any(|b| matches!(b, ToolResultContentBlock::Image { .. }))
                {
                    blocks.push(ToolResultContentBlock::Text { text: text.clone() });
                } else {
                    result.push(ApiContentBlock::Text {
                        text: text.clone(),
                        cache_control: None,
                    });
                }
            }
            ContentBlock::AnthropicThinking {
                thinking,
                signature,
            } => {
                result.push(ApiContentBlock::Thinking {
                    thinking: thinking.clone(),
                    signature: signature.clone(),
                });
            }
            ContentBlock::ToolUse {
                id, name, input, ..
            } => {
                result.push(ApiContentBlock::ToolUse {
                    id: sanitize_tool_id(id),
                    name: if is_oauth {
                        map_tool_name_for_oauth(name)
                    } else {
                        name.clone()
                    },
                    input: if input.is_object() {
                        input.clone()
                    } else {
                        serde_json::json!({})
                    },
                    cache_control: None,
                });
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                result.push(ApiContentBlock::ToolResult {
                    tool_use_id: sanitize_tool_id(tool_use_id),
                    content: ToolResultContent::Text(content.clone()),
                    is_error: is_error.unwrap_or(false),
                });
            }
            ContentBlock::Image { media_type, data } => {
                let img_block = ToolResultContentBlock::Image {
                    source: ApiImageSource {
                        kind: "base64".to_string(),
                        media_type: media_type.clone(),
                        data: data.clone(),
                    },
                };
                if let Some(ApiContentBlock::ToolResult { content, .. }) = result.last_mut() {
                    match content {
                        ToolResultContent::Text(text) => {
                            let text_block = ToolResultContentBlock::Text {
                                text: std::mem::take(text),
                            };
                            *content = ToolResultContent::Blocks(vec![text_block, img_block]);
                        }
                        ToolResultContent::Blocks(blocks) => {
                            blocks.push(img_block);
                        }
                    }
                } else {
                    result.push(ApiContentBlock::Image {
                        source: ApiImageSource {
                            kind: "base64".to_string(),
                            media_type: media_type.clone(),
                            data: data.clone(),
                        },
                    });
                }
            }
            _ => {}
        }
    }
    result
}
