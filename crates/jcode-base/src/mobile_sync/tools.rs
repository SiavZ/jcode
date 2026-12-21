// Purpose: Build compact tool summaries, input previews and bounded structured calls and results.
// Invariants: Count JSON bytes with the wire serializer, enforce UTF-16 prose limits and fall back when cards exceed the budget.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/tools.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/tools.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload_tests.rs
// ├── crates/jcode-base/src/mobile_sync_byte_count_tests.rs
// ├── crates/jcode-base/src/mobile_sync_direct_count_tests.rs
// └── crates/jcode-base/src/mobile_sync_tests/structured.rs
use super::*;

pub(super) fn append_tool_summary(out: &mut BoundedText, name: &str, input: &serde_json::Value) {
    let detail = input
        .get("intent")
        .or_else(|| input.get("command"))
        .or_else(|| input.get("file_path"))
        .or_else(|| input.get("query"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    out.push("🔧 ");
    out.push(name);
    if !detail.is_empty() {
        out.push(": ");
        if !out.truncated {
            out.push(&truncate(detail, 200));
        }
    }
}

/// Bound serialization work as well as the retained input. Large inputs become
/// a valid JSON string preview, never an invalid/truncated JSON object.
pub(super) fn bounded_tool_input(input: &serde_json::Value) -> serde_json::Value {
    struct Preview(Vec<u8>);
    impl std::io::Write for Preview {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let available = MAX_TOOL_INPUT_BYTES.saturating_sub(self.0.len());
            self.0
                .extend_from_slice(&bytes[..bytes.len().min(available)]);
            if bytes.len() > available {
                Err(std::io::Error::other("tool input preview full"))
            } else {
                Ok(bytes.len())
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut preview = Preview(Vec::new());
    if serde_json::to_writer(&mut preview, input).is_ok() {
        match serde_json::from_slice(&preview.0) {
            Ok(messages) => messages,
            Err(error) => {
                crate::logging::debug(&format!("Cannot decode mobile preview cache: {error}"));
                serde_json::Value::Null
            }
        }
    } else {
        serde_json::Value::String(format!(
            "{}\n… (truncated)",
            String::from_utf8_lossy(&preview.0)
        ))
    }
}

// Use the same serializer as the wire representation without allocating and
// copying a JSON buffer that would immediately be discarded.
pub(super) fn serialized_byte_len(value: &impl Serialize) -> serde_json::Result<usize> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            // This sink always consumes a complete slice and cannot return
            // Interrupted or WriteZero. Avoid the generic partial-write loop.
            self.0 += bytes.len();
            Ok(())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

pub(super) fn structured_tools(
    blocks: &[ContentBlock],
) -> Option<(String, Vec<WireToolCall>, Vec<WireToolResult>)> {
    if !blocks.iter().any(|block| {
        matches!(
            block,
            ContentBlock::ToolUse { .. } | ContentBlock::ToolResult { .. }
        )
    }) {
        return None;
    }
    let mut prose = BoundedText::new(MAX_TEXT_CHARS);
    let mut has_prose = false;
    let mut calls = Vec::new();
    let mut results = Vec::new();
    let mut preview_budget = MAX_STRUCTURED_BYTES;
    for block in blocks {
        match block {
            ContentBlock::Text { text, .. }
                if !text.trim_start().is_empty()
                    && !text.trim_start().starts_with("<system-reminder>") =>
            {
                if has_prose {
                    prose.push("\n\n");
                }
                prose.push(text);
                has_prose = true;
            }
            ContentBlock::ToolUse {
                id, name, input, ..
            } => {
                // Fall back to the existing summaries as a whole if identities
                // cannot be represented safely. Never truncate IDs into aliases.
                if calls.len() == MAX_STRUCTURED_TOOLS
                    || id.is_empty()
                    || id.len() > MAX_TOOL_ID_BYTES
                    || name.is_empty()
                {
                    return None;
                }
                calls.push(WireToolCall {
                    id: id.clone(),
                    name: name.chars().take(128).collect(),
                    // Generic tools keep their small textual previews. A document
                    // must reach the phone intact or stay inert. Only copy the two
                    // public fields and cap the aggregate before allocating.
                    input: if name == "inline_html" {
                        let title = input.get("title")?.as_str()?;
                        let html = input.get("html")?.as_str()?;
                        if title.trim().is_empty() || html.trim().is_empty() {
                            return None;
                        }
                        preview_budget = preview_budget
                            .checked_sub(title.len())?
                            .checked_sub(html.len())?;
                        serde_json::json!({"title":title, "html":html})
                    } else {
                        bounded_tool_input(input)
                    },
                });
            }
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                if results.len() == MAX_STRUCTURED_TOOLS
                    || tool_use_id.is_empty()
                    || tool_use_id.len() > MAX_TOOL_ID_BYTES
                {
                    return None;
                }
                results.push(WireToolResult {
                    tool_use_id: tool_use_id.clone(),
                    content: truncate(content, MAX_TOOL_RESULT_CHARS),
                    is_error: is_error.unwrap_or(false),
                });
            }
            // Reasoning, signatures, images and hidden reminders are not wire prose.
            _ => {}
        }
    }
    if calls.is_empty() && results.is_empty() {
        return None;
    }
    // Backend limits are UTF-16 code units for prose and 256 KiB serialized
    // metadata. Reserve room for the JSON property names/envelope.
    if prose.text.encode_utf16().count() > 200_000 {
        return None;
    }
    let structured_bytes = match serialized_byte_len(&(&calls, &results)) {
        Ok(bytes) => bytes,
        Err(error) => {
            crate::logging::debug(&format!("Cannot serialize mobile tool metadata: {error}"));
            return None;
        }
    };
    if structured_bytes > MAX_STRUCTURED_BYTES {
        return None;
    }
    Some((prose.text, calls, results))
}
