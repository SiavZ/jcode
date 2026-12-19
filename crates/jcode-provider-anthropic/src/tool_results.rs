// Purpose: Fold available references into results, recover orphaned answers and supply missing adjacent replies.
// Invariants: Keep reference-only results separate from text and match each result to the preceding assistant call.
// Outbound module/file tree:
// crates/jcode-provider-anthropic/src/tool_results.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic/src/tool_results.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// └── crates/jcode-provider-anthropic/src/messages.rs
use super::*;

/// Fold `ContentBlock::ToolReference` blocks into their tool_result.
///
/// The API rejects a tool_result that mixes `tool_reference` blocks with any
/// other content, so the referencing tool_result carries only references; its
/// original text moves to a sibling text block right after the tool_results,
/// keeping them contiguous. Only references to tools in this request's
/// catalog are emitted.
pub(super) fn apply_tool_references(
    content: &mut Vec<ApiContentBlock>,
    blocks: &[ContentBlock],
    is_oauth: bool,
    available: &std::collections::HashSet<&str>,
) {
    use std::collections::HashMap;
    let mut refs: HashMap<String, Vec<String>> = HashMap::new();
    for block in blocks {
        if let ContentBlock::ToolReference {
            tool_use_id,
            tool_name,
        } = block
        {
            let name = if is_oauth {
                map_tool_name_for_oauth(tool_name)
            } else {
                tool_name.clone()
            };
            if !available.contains(name.as_str()) {
                continue;
            }
            let entry = refs.entry(sanitize_tool_id(tool_use_id)).or_default();
            if !entry.contains(&name) {
                entry.push(name);
            }
        }
    }
    if refs.is_empty() {
        return;
    }
    let mut moved_text: Vec<ApiContentBlock> = Vec::new();
    for block in content.iter_mut() {
        let ApiContentBlock::ToolResult {
            tool_use_id,
            content: result_content,
            ..
        } = block
        else {
            continue;
        };
        let Some(names) = refs.remove(tool_use_id.as_str()) else {
            continue;
        };
        let previous = std::mem::replace(
            result_content,
            ToolResultContent::Blocks(
                names
                    .into_iter()
                    .map(|tool_name| ToolResultContentBlock::ToolReference { tool_name })
                    .collect(),
            ),
        );
        let texts: Vec<String> = match previous {
            ToolResultContent::Text(text) => vec![text],
            ToolResultContent::Blocks(blocks) => blocks
                .into_iter()
                .filter_map(|b| match b {
                    ToolResultContentBlock::Text { text } => Some(text),
                    _ => None,
                })
                .collect(),
        };
        for text in texts.into_iter().filter(|t| !t.trim().is_empty()) {
            moved_text.push(ApiContentBlock::Text {
                text,
                cache_control: None,
            });
        }
    }
    if moved_text.is_empty() {
        return;
    }
    let insert_at = content
        .iter()
        .rposition(|b| matches!(b, ApiContentBlock::ToolResult { .. }))
        .map_or(0, |i| i + 1);
    content.splice(insert_at..insert_at, moved_text);
}

/// Rewrite any `tool_result` whose `tool_use_id` is not answered by a `tool_use`
/// in the immediately preceding assistant message into a plain text block.
///
/// Anthropic rejects the whole request (400 "unexpected `tool_use_id` found in
/// `tool_result` blocks") when a result is not paired with the previous
/// message. This happens when a late tool result is persisted after the
/// interrupt repair already answered the call and a new assistant turn was
/// written, leaving the result stranded after an unrelated message. Keeping the
/// output as text preserves the information while making the history sendable.
pub(super) fn rewrite_orphaned_tool_results(messages: &mut [ApiMessage]) {
    use std::collections::HashSet;

    let mut rewritten = 0usize;
    for i in 0..messages.len() {
        if messages[i].role != "user" {
            continue;
        }
        let expected: HashSet<String> = if i > 0 && messages[i - 1].role == "assistant" {
            messages[i - 1]
                .content
                .iter()
                .filter_map(|b| match b {
                    ApiContentBlock::ToolUse { id, .. } => Some(id.clone()),
                    _ => None,
                })
                .collect()
        } else {
            HashSet::new()
        };

        let has_orphan = messages[i].content.iter().any(|b| {
            matches!(b, ApiContentBlock::ToolResult { tool_use_id, .. } if !expected.contains(tool_use_id))
        });
        if !has_orphan {
            continue;
        }

        let mut paired: Vec<ApiContentBlock> = Vec::new();
        let mut other: Vec<ApiContentBlock> = Vec::new();
        for block in std::mem::take(&mut messages[i].content) {
            match block {
                ApiContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } if !expected.contains(&tool_use_id) => {
                    rewritten += 1;
                    let label = if is_error {
                        "Recovered orphaned tool error"
                    } else {
                        "Recovered orphaned tool output"
                    };
                    match content {
                        ToolResultContent::Text(text) => other.push(ApiContentBlock::Text {
                            text: format!("[{label}: {tool_use_id}]\n{text}"),
                            cache_control: None,
                        }),
                        ToolResultContent::Blocks(blocks) => {
                            other.push(ApiContentBlock::Text {
                                text: format!("[{label}: {tool_use_id}]"),
                                cache_control: None,
                            });
                            for b in blocks {
                                other.push(match b {
                                    ToolResultContentBlock::Text { text } => {
                                        ApiContentBlock::Text {
                                            text,
                                            cache_control: None,
                                        }
                                    }
                                    ToolResultContentBlock::Image { source } => {
                                        ApiContentBlock::Image { source }
                                    }
                                    // A tool_reference is only valid inside a
                                    // paired tool_result, so keep just the name.
                                    ToolResultContentBlock::ToolReference { tool_name } => {
                                        ApiContentBlock::Text {
                                            text: format!("[tool reference: {tool_name}]"),
                                            cache_control: None,
                                        }
                                    }
                                });
                            }
                        }
                    }
                }
                b @ ApiContentBlock::ToolResult { .. } => paired.push(b),
                b => other.push(b),
            }
        }
        // Paired tool_results must lead the user turn.
        paired.extend(other);
        messages[i].content = paired;
    }

    if rewritten > 0 {
        jcode_logging::warn(&format!(
            "[anthropic] Rewrote {rewritten} orphaned tool_result(s) as text to prevent a 400"
        ));
    }
}

/// Text of the synthetic tool_result injected for a tool_use whose real result
/// exists but is not in the message right after the call.
const DISPLACED_TOOL_RESULT_TEXT: &str =
    "[Tool output was recorded later in the conversation and is included there as text]";

/// Guarantee every `tool_use` is answered by a `tool_result` in the
/// immediately following user message.
///
/// The dangling repair only covers tool_uses with no result anywhere in the
/// transcript. A result that exists but arrived after another assistant turn is
/// rewritten to text by [`rewrite_orphaned_tool_results`], which would leave the
/// call unanswered and the request rejected with a 400. Inject an error
/// tool_result for each such call, at the front of the next user message, or
/// in a new user message when the next message is not a user turn.
pub(super) fn answer_unpaired_tool_uses(messages: &mut Vec<ApiMessage>) {
    use std::collections::HashSet;

    let mut injected = 0usize;
    let mut i = 0;
    while i < messages.len() {
        if messages[i].role != "assistant" {
            i += 1;
            continue;
        }
        let tool_use_ids: Vec<String> = messages[i]
            .content
            .iter()
            .filter_map(|b| match b {
                ApiContentBlock::ToolUse { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        if tool_use_ids.is_empty() {
            i += 1;
            continue;
        }
        let next_is_user = messages.get(i + 1).is_some_and(|m| m.role == "user");
        let answered: HashSet<String> = if next_is_user {
            messages[i + 1]
                .content
                .iter()
                .filter_map(|b| match b {
                    ApiContentBlock::ToolResult { tool_use_id, .. } => Some(tool_use_id.clone()),
                    _ => None,
                })
                .collect()
        } else {
            HashSet::new()
        };
        let synthetic: Vec<ApiContentBlock> = tool_use_ids
            .into_iter()
            .filter(|id| !answered.contains(id))
            .map(|id| ApiContentBlock::ToolResult {
                tool_use_id: id,
                content: ToolResultContent::Text(DISPLACED_TOOL_RESULT_TEXT.to_string()),
                is_error: true,
            })
            .collect();
        if !synthetic.is_empty() {
            injected += synthetic.len();
            if next_is_user {
                // tool_results must lead the user turn. Place the synthetic
                // results after any existing paired results.
                let content = &mut messages[i + 1].content;
                let insert_at = content
                    .iter()
                    .position(|b| !matches!(b, ApiContentBlock::ToolResult { .. }))
                    .unwrap_or(content.len());
                content.splice(insert_at..insert_at, synthetic);
            } else {
                messages.insert(
                    i + 1,
                    ApiMessage {
                        role: "user".to_string(),
                        content: synthetic,
                    },
                );
            }
        }
        i += 2;
    }

    if injected > 0 {
        jcode_logging::warn(&format!(
            "[anthropic] Injected {injected} synthetic tool_result(s) for tool_use(s) whose \
             result was not in the next message, to prevent a 400"
        ));
    }
}
