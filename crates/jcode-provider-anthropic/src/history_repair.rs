// Purpose: Deduplicate persisted calls and results, move late answers and repair dangling server searches.
// Invariants: Move associated attachments with results, retain a final paused search and share unaffected message content.
// Outbound module/file tree:
// crates/jcode-provider-anthropic/src/history_repair.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── crates/jcode-provider-anthropic/src/repair_cow_tests.rs
// ├── crates/jcode-provider-anthropic/src/repair_efficiency_tests.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic/src/history_repair.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/repair_cow_tests.rs
// ├── crates/jcode-provider-anthropic/src/repair_cpu_probe.rs
// └── crates/jcode-provider-anthropic/src/repair_efficiency_tests.rs
//! History repairs applied before replaying a conversation to Anthropic.
//!
//! Each pass fixes one way a persisted transcript can violate the API's
//! tool_use/tool_result pairing rules, which otherwise 400s every request.

use super::*;

#[cfg(test)]
#[path = "repair_efficiency_tests.rs"]
mod repair_efficiency_tests;

#[cfg(test)]
#[path = "repair_cow_tests.rs"]
mod repair_cow_tests;

/// Preserve the shared payload unless a block is actually removed. The predicate
/// runs exactly once per block, retaining its original traversal order.
fn filter_message_content<'a>(
    message: &'a Message,
    mut keep: impl FnMut(&'a ContentBlock) -> bool,
) -> Message {
    let mut content: Option<Vec<ContentBlock>> = None;
    for (index, block) in message.content.iter().enumerate() {
        if keep(block) {
            if let Some(content) = &mut content {
                if content.capacity() == 0 {
                    content.reserve_exact(message.content.len() - index);
                }
                content.push(block.clone());
            }
        } else if content.is_none() {
            let mut kept = Vec::with_capacity(if index == 0 {
                0
            } else {
                message.content.len() - 1
            });
            kept.extend_from_slice(&message.content[..index]);
            content = Some(kept);
        }
    }
    match content {
        Some(content) => Message {
            content: content.into(),
            ..message.clone()
        },
        None => message.clone(),
    }
}

/// Move each `tool_result` that is not in the message directly after its
/// `tool_use` up into a user message placed directly after the assistant
/// message that made the call. Results already in the right place are left
/// alone. Runs after dedupe, so each id has at most one result.
pub(crate) fn hoist_late_tool_results(messages: &[Message]) -> Vec<Message> {
    use std::collections::{HashMap, HashSet};

    // Assistant message index that made each call.
    let mut call_at: HashMap<&str, usize> = HashMap::new();
    for (mi, msg) in messages.iter().enumerate() {
        if matches!(msg.role, Role::Assistant) {
            for block in &msg.content {
                if let ContentBlock::ToolUse { id, .. } = block {
                    call_at.insert(id, mi);
                }
            }
        }
    }

    // Results that are not in the message right after their call. Consecutive
    // messages of one role are merged into one later, so compare "turn"
    // positions: parallel calls stored as one user message per result, and
    // back-to-back assistant messages, each collapse into a single turn.
    let turn: Vec<usize> = {
        let mut t = 0usize;
        let mut prev: Option<bool> = None;
        messages
            .iter()
            .map(|m| {
                let is_user = matches!(m.role, Role::User);
                if prev.is_some_and(|p| p != is_user) {
                    t += 1;
                }
                prev = Some(is_user);
                t
            })
            .collect()
    };
    let mut late: HashSet<(usize, usize)> = HashSet::new();
    let mut moved: HashMap<usize, Vec<ContentBlock>> = HashMap::new();
    for (mi, msg) in messages.iter().enumerate() {
        for (bi, block) in msg.content.iter().enumerate() {
            let ContentBlock::ToolResult { tool_use_id, .. } = block else {
                continue;
            };
            let Some(&call) = call_at.get(tool_use_id.as_str()) else {
                continue; // no call anywhere: nothing to pair with
            };
            let in_place = turn[mi] == turn[call] + 1;
            if !in_place {
                // Insert after the last message of the call's turn, so a run
                // of assistant messages stays one turn.
                let anchor = (call..messages.len())
                    .take_while(|&i| turn[i] == turn[call])
                    .last()
                    .unwrap_or(call);
                let dest = moved.entry(anchor).or_default();
                for j in std::iter::once(bi).chain(attached_to_result(&msg.content, bi)) {
                    late.insert((mi, j));
                    dest.push(msg.content[j].clone());
                }
            }
        }
    }
    if late.is_empty() {
        return messages.to_vec();
    }
    jcode_logging::warn(&format!(
        "[anthropic] Moved {} late tool_result block(s) up to directly follow their tool_use",
        late.len()
    ));

    let mut out: Vec<Message> = Vec::with_capacity(messages.len() + moved.len());
    for (mi, msg) in messages.iter().enumerate() {
        if !msg.content.is_empty() {
            let mut bi = 0;
            let message = filter_message_content(msg, |_| {
                let keep = !late.contains(&(mi, bi));
                bi += 1;
                keep
            });
            if !message.content.is_empty() {
                out.push(message);
            }
        }
        if let Some(results) = moved.remove(&mi) {
            // Same-role merging later folds this into the next user message
            // when there is one, keeping the results first.
            out.push(Message {
                role: Role::User,
                content: results.into(),
                timestamp: msg.timestamp,
                tool_duration_ms: None,
            });
        }
    }
    out
}

/// Indices of the blocks that belong to the tool_result at `result_idx`, in
/// order. A tool output is stored as the result followed by its images (each
/// optionally followed by an "[Attached image ...]" label) and then its
/// `ToolReference` blocks, so those travel with the result when it moves.
/// References for the same call elsewhere in the message are included too,
/// since they are matched to the result by id within one message.
pub(crate) fn attached_to_result(blocks: &[ContentBlock], result_idx: usize) -> Vec<usize> {
    const IMAGE_LABEL_PREFIX: &str = "[Attached image associated with the preceding tool result:";
    let ContentBlock::ToolResult { tool_use_id, .. } = &blocks[result_idx] else {
        return Vec::new();
    };
    let is_own_reference = |block: &ContentBlock| matches!(block, ContentBlock::ToolReference { tool_use_id: id, .. } if id == tool_use_id);
    let mut attached = Vec::new();
    let mut after_image = false;
    let mut end = result_idx + 1;
    while let Some(block) = blocks.get(end) {
        let belongs = match block {
            ContentBlock::Image { .. } => true,
            ContentBlock::Text { text, .. } => after_image && text.starts_with(IMAGE_LABEL_PREFIX),
            other => is_own_reference(other),
        };
        if !belongs {
            break;
        }
        after_image = matches!(block, ContentBlock::Image { .. });
        attached.push(end);
        end += 1;
    }
    attached.extend(
        blocks
            .iter()
            .enumerate()
            .skip(end)
            .filter(|(_, block)| is_own_reference(block))
            .map(|(i, _)| i),
    );
    attached
}

/// Returns true when a tool_result body is one of the synthetic placeholders
/// injected by the missing tool-output repair paths rather than real output.
pub(crate) fn is_placeholder_tool_result(content: &str, is_error: Option<bool>) -> bool {
    is_error.unwrap_or(false)
        && (content.contains(TOOL_OUTPUT_MISSING_TEXT)
            || content.contains("[Session interrupted before tool execution completed]"))
}

/// Repair persisted Anthropic native web-search blocks that no longer form a valid pair.
///
/// An interrupted turn can persist a server_tool_use without its matching
/// web_search_tool_result. Replaying that block verbatim causes Anthropic to
/// reject the entire request with a 400. In completed history, an orphaned
/// server-tool block is dropped rather than inventing a server response; a
/// final assistant turn ending on an unmatched server-tool block is preserved
/// because that is the valid pause_turn resume shape.
pub(crate) fn repair_dangling_anthropic_server_tools(messages: &[Message]) -> Vec<Message> {
    use std::collections::HashSet;

    let mut starts = HashSet::new();
    let mut results = HashSet::new();
    for msg in messages {
        for block in &msg.content {
            let ContentBlock::ProviderNative { provider, item } = block else {
                continue;
            };
            if provider != jcode_message_types::provider_native::PROVIDER_NATIVE_ANTHROPIC {
                continue;
            }
            match item.get("type").and_then(Value::as_str) {
                Some("server_tool_use") => {
                    if let Some(id) = item.get("id").and_then(Value::as_str) {
                        starts.insert(id);
                    }
                }
                Some("web_search_tool_result") => {
                    if let Some(id) = item.get("tool_use_id").and_then(Value::as_str) {
                        results.insert(id);
                    }
                }
                _ => {}
            }
        }
    }

    let final_paused_id = messages.last().and_then(|message| {
        if !matches!(message.role, Role::Assistant) {
            return None;
        }
        let Some(ContentBlock::ProviderNative { provider, item }) = message.content.last() else {
            return None;
        };
        if provider != jcode_message_types::provider_native::PROVIDER_NATIVE_ANTHROPIC {
            return None;
        }
        (item.get("type").and_then(Value::as_str) == Some("server_tool_use"))
            .then(|| item.get("id").and_then(Value::as_str))
            .flatten()
    });

    let mut repaired = Vec::with_capacity(messages.len());
    for message in messages {
        if message.content.is_empty() {
            continue;
        }
        // Allocate only at the first removal. Until then the original shared
        // payload remains usable, including for histories with valid native tools.
        let mut content: Option<Vec<ContentBlock>> = None;
        for (index, block) in message.content.iter().enumerate() {
            let keep = match block {
                ContentBlock::ProviderNative { provider, item }
                    if provider
                        == jcode_message_types::provider_native::PROVIDER_NATIVE_ANTHROPIC =>
                {
                    match item.get("type").and_then(Value::as_str) {
                        Some("server_tool_use") => item
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| results.contains(id) || final_paused_id == Some(id)),
                        Some("web_search_tool_result") => item
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| starts.contains(id)),
                        _ => true,
                    }
                }
                _ => true,
            };
            if keep {
                if let Some(content) = &mut content {
                    content.push(block.clone());
                }
            } else if content.is_none() {
                // A removed prefix may leave no surviving blocks at all.
                // Do not allocate until there is something worth retaining.
                let mut kept = Vec::with_capacity(if index == 0 {
                    0
                } else {
                    message.content.len() - 1
                });
                kept.extend_from_slice(&message.content[..index]);
                content = Some(kept);
            }
        }

        if let Some(content) = content {
            if !content.is_empty() {
                repaired.push(Message {
                    content: content.into(),
                    ..message.clone()
                });
            }
        } else if !message.content.is_empty() {
            repaired.push(message.clone());
        }
    }
    repaired
}

/// Keep only the first `tool_use` block for each id. Anthropic requires every
/// `tool_use` to be answered by a `tool_result` in the very next message, and a
/// repeated id can never satisfy that because its result is deduplicated to
/// the first occurrence.
pub(crate) fn dedupe_tool_uses(messages: &[Message]) -> Vec<Message> {
    use std::collections::HashSet;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut duplicate_seen = false;
    for msg in messages {
        for block in &msg.content {
            if let ContentBlock::ToolUse { id, .. } = block
                && !seen.insert(id.as_str())
            {
                duplicate_seen = true;
            }
        }
    }
    if !duplicate_seen {
        return messages.to_vec();
    }

    let mut kept: HashSet<&str> = HashSet::new();
    let mut dropped = 0usize;
    let out = messages
        .iter()
        .map(|msg| {
            filter_message_content(msg, |block| match block {
                ContentBlock::ToolUse { id, .. } => {
                    let keep = kept.insert(id.as_str());
                    if !keep {
                        dropped += 1;
                    }
                    keep
                }
                _ => true,
            })
        })
        .collect();
    jcode_logging::warn(&format!(
        "[anthropic] Dropped {dropped} repeated tool_use block(s); each tool_use id may appear only once"
    ));
    out
}

/// Remove duplicate `tool_result` blocks so each `tool_use_id` is answered
/// exactly once, preferring real output over a synthetic placeholder.
/// Messages left with no content at all are dropped by the caller's
/// `!content.is_empty()` guard.
pub(crate) fn dedupe_tool_results(messages: &[Message]) -> Vec<Message> {
    use std::collections::HashMap;

    // Winner position per tool_use_id: the first real result if one exists,
    // otherwise the first occurrence at all.
    let mut winner: HashMap<&str, (usize, usize)> = HashMap::new();
    let mut winner_is_real: HashMap<&str, bool> = HashMap::new();
    let mut duplicate_seen = false;

    for (mi, msg) in messages.iter().enumerate() {
        for (bi, block) in msg.content.iter().enumerate() {
            let ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } = block
            else {
                continue;
            };
            let real = !is_placeholder_tool_result(content, *is_error);
            match winner_is_real.get(tool_use_id.as_str()) {
                None => {
                    winner.insert(tool_use_id, (mi, bi));
                    winner_is_real.insert(tool_use_id, real);
                }
                Some(false) if real => {
                    // Upgrade a placeholder winner to the real output.
                    winner.insert(tool_use_id, (mi, bi));
                    winner_is_real.insert(tool_use_id, true);
                    duplicate_seen = true;
                }
                Some(_) => duplicate_seen = true,
            }
        }
    }

    if !duplicate_seen {
        return messages.to_vec();
    }

    let dropped = std::cell::Cell::new(0usize);
    let out: Vec<Message> = messages
        .iter()
        .enumerate()
        .map(|(mi, msg)| {
            let mut bi = 0usize;
            filter_message_content(msg, |block| {
                let index = bi;
                bi += 1;
                let ContentBlock::ToolResult { tool_use_id, .. } = block else {
                    return true;
                };
                let keep = winner.get(tool_use_id.as_str()) == Some(&(mi, index));
                if !keep {
                    dropped.set(dropped.get() + 1);
                }
                keep
            })
        })
        .collect();

    if dropped.get() > 0 {
        jcode_logging::warn(&format!(
            "[anthropic] Dropped {} duplicate tool_result block(s); each tool_use_id may be \
             answered only once",
            dropped.get()
        ));
    }
    out
}
