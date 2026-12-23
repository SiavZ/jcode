// Purpose: Collect provider-native items and splice them back into streamed text in arrival order.
// Invariants: Skip transient OpenAI snapshots and reject suffix edits that would reorder items.
// Outbound module/file tree:
// crates/jcode-message-types/src/provider_native/items.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-message-types/src/stream.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-message-types/src/provider_native/items.rs
// └── crates/jcode-message-types/src/provider_native.rs
use super::{PROVIDER_NATIVE_ANTHROPIC, PROVIDER_NATIVE_OPENAI, openai_search_input, str_field};
use serde_json::Value;

/// Collects provider-native items streamed during one assistant response,
/// remembering where each landed in the streamed text. Interleaving them back in
/// arrival order matters: Anthropic requires a paused (`pause_turn`) turn to be
/// resent exactly as produced, and citations reference text after the results.
#[derive(Debug, Default, Clone)]
pub struct ProviderNativeItems {
    /// (byte offset into the response text at arrival, replayable block)
    pub(super) items: Vec<(usize, crate::ContentBlock)>,
}

impl ProviderNativeItems {
    /// Record an item that arrived after `text_len` bytes of response text.
    pub fn push(&mut self, text_len: usize, provider: String, item: Value) {
        // OpenAI's added snapshot is a live timing signal, not a replayable
        // output item. Only persist the authoritative completed snapshot.
        if provider == PROVIDER_NATIVE_OPENAI
            && str_field(&item, "type") == Some("web_search_call")
            && matches!(
                str_field(&item, "status"),
                Some("in_progress" | "searching")
            )
        {
            return;
        }
        self.items.push((
            text_len,
            crate::ContentBlock::ProviderNative { provider, item },
        ));
    }

    /// Reasoning can occur on either side of a hosted clock call. Appending
    /// all reasoning at the end instead changes the stateless replay order.
    pub fn push_openai_reasoning(
        &mut self,
        text_len: usize,
        id: String,
        summary: Vec<String>,
        encrypted_content: Option<String>,
        status: Option<String>,
    ) {
        self.items.push((
            text_len,
            crate::ContentBlock::OpenAIReasoning {
                id,
                summary,
                encrypted_content,
                status,
            },
        ));
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Correct trailing text without moving native items to stale byte offsets.
    /// A native item inside the replaced message is an ambiguous boundary, so
    /// leave that unexpected snapshot untouched rather than reorder replay.
    pub fn replace_text_suffix(&mut self, text: &mut String, old: &str, new: &str) -> bool {
        let Some(start) = text.len().checked_sub(old.len()) else {
            return false;
        };
        let end = text.len();
        if self
            .items
            .iter()
            .any(|(offset, _)| *offset > start && *offset < end)
        {
            return false;
        }
        if crate::replace_text_suffix(text, old, new).is_none() {
            return false;
        }
        for (offset, _) in &mut self.items {
            if *offset >= end {
                *offset = text.len();
            }
        }
        true
    }

    /// Input of the recorded call start with this id, for rendering its result.
    #[inline]
    pub fn call_input(&self, id: &str) -> Value {
        if self.items.is_empty() {
            return Value::Null;
        }
        // Match call starts on borrowed fields before cloning the selected input.
        // Completed items can have expensive display summaries we never consume.
        self.items
            .iter()
            .find_map(|(_, block)| {
                let crate::ContentBlock::ProviderNative { provider, item } = block else {
                    return None;
                };
                match (provider.as_str(), str_field(item, "type")) {
                    (PROVIDER_NATIVE_ANTHROPIC, Some("server_tool_use"))
                        if str_field(item, "id") == Some(id) =>
                    {
                        Some(item.get("input").cloned().unwrap_or(Value::Null))
                    }
                    (PROVIDER_NATIVE_OPENAI, Some("web_search_call"))
                        if str_field(item, "id").unwrap_or("") == id
                            && matches!(
                                str_field(item, "status"),
                                Some("in_progress" | "searching")
                            ) =>
                    {
                        Some(openai_search_input(item).unwrap_or(Value::Null))
                    }
                    _ => None,
                }
            })
            .unwrap_or(Value::Null)
    }

    /// Build the content blocks for `text` with the recorded items spliced in
    /// at their arrival offsets. Offsets past the end (or not on a char
    /// boundary) clamp to the nearest valid position. Empty text segments are
    /// skipped. With no items this is just the single text block (if any).
    pub fn interleave(&self, text: &str) -> Vec<crate::ContentBlock> {
        let mut blocks = Vec::new();
        let mut cursor = 0usize;
        let push_text = |blocks: &mut Vec<crate::ContentBlock>, segment: &str| {
            if !segment.trim().is_empty() {
                blocks.push(crate::ContentBlock::Text {
                    text: segment.to_string(),
                    cache_control: None,
                });
            }
        };
        for (offset, block) in &self.items {
            let mut at = (*offset).clamp(cursor, text.len());
            while !text.is_char_boundary(at) {
                at += 1;
            }
            push_text(&mut blocks, &text[cursor..at]);
            cursor = at;
            blocks.push(block.clone());
        }
        push_text(&mut blocks, &text[cursor..]);
        blocks
    }
}
