// Purpose: Identify the submitted prefix already represented in a native checkpoint.
// Invariants: Require role and content equality and consume only complete ordered tool receipts.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/conversation/receipts.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/conversation/receipts.rs
// └── crates/jcode-app-core/src/serverless_runtime/conversation.rs
use crate::message::{ContentBlock, Message, Role};
use anyhow::Result;

// Local timestamps and tool durations can differ between the relay and gateway.
fn same_message(a: &Message, b: &Message) -> Result<bool> {
    Ok(a.role == b.role && serde_json::to_value(&a.content)? == serde_json::to_value(&b.content)?)
}

fn starts_with(messages: &[Message], prefix: &[Message]) -> Result<bool> {
    if messages.len() < prefix.len() {
        return Ok(false);
    }
    for (message, prior) in messages.iter().zip(prefix) {
        if !same_message(message, prior)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// take_relayed_round can split a native assistant message containing several
// calls into one assistant/user pair per receipt. Only the first gets the text.
fn split_receipts_len(reply: &[Message], rounds: &[Message]) -> Result<Option<usize>> {
    let mut native = rounds.iter();
    // An odd trailing message is not a receipt pair and stays in the new input.
    let (pairs, _) = reply.as_chunks::<2>();
    let mut echoed = pairs.iter();
    let mut consumed = 0;
    while let Some(assistant) = native.next() {
        let blocks = assistant.content.as_slice();
        let first = usize::from(matches!(blocks.first(), Some(ContentBlock::Text { .. })));
        if assistant.role != Role::Assistant || first == blocks.len() {
            return Ok(None);
        }
        for (index, block) in blocks[first..].iter().enumerate() {
            let (ContentBlock::ToolUse { id, .. }, Some(result), Some([call, receipt])) =
                (block, native.next(), echoed.next())
            else {
                return Ok(None);
            };
            let expected = if index == 0 {
                &blocks[..=first]
            } else {
                std::slice::from_ref(block)
            };
            if call.role != Role::Assistant
                || serde_json::to_value(&call.content)? != serde_json::to_value(expected)?
                || result.role != Role::User
                || !matches!(result.content.as_slice(), [ContentBlock::ToolResult { tool_use_id, .. }] if tool_use_id == id)
                || !same_message(receipt, result)?
            {
                return Ok(None);
            }
            consumed += 2;
        }
    }
    Ok(Some(consumed))
}

/// Number of submitted messages already represented by the native checkpoint.
pub(super) fn relay_prefix_len(
    submitted: &[Message],
    baseline: &[Message],
    native: &[Message],
) -> Result<Option<usize>> {
    let Some((answer, input)) = baseline.split_last() else {
        return Ok(None);
    };
    // Always verify the entire prior request, including the part that the
    // gateway summarized. A matching prompt alone is not continuity evidence.
    if submitted.len() < baseline.len() || !starts_with(submitted, input)? {
        return Ok(None);
    }
    let reply = &submitted[input.len()..];
    if same_message(answer, &reply[0])? {
        return Ok(Some(baseline.len())); // Text-only relay.
    }

    // Streaming relays also record the tool rounds before the final text.
    // Anchor those rounds to the native turn, not an arbitrary occurrence of
    // the answer. Missing, edited or truncated receipts must not restore it.
    let Some(prompt) = input.last() else {
        return Ok(None);
    };
    if reply[0].role != Role::Assistant
        || !reply[0]
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolUse { .. }))
    {
        return Ok(None);
    }
    let Some(start) = native.iter().rposition(|m| {
        m.role == Role::User
            && !m
                .content
                .iter()
                .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
    }) else {
        return Ok(None);
    };
    let [native_prompt, rounds @ .., native_answer] = &native[start..] else {
        return Ok(None);
    };
    if rounds.last().is_none_or(|m| m.role != Role::User)
        || answer.role != Role::Assistant
        || !same_message(prompt, native_prompt)?
        || !same_message(answer, native_answer)?
    {
        return Ok(None);
    }
    let echoed = if starts_with(reply, rounds)? {
        rounds.len()
    } else if let Some(count) = split_receipts_len(reply, rounds)? {
        count
    } else {
        return Ok(None);
    };
    let Some(final_message) = reply.get(echoed) else {
        return Ok(None);
    };
    Ok(same_message(answer, final_message)?.then_some(baseline.len() + echoed))
}
