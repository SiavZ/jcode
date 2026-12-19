// Purpose: Turn repaired chat history into alternating Messages API turns with contiguous tool results.
// Invariants: Repair stored pairs before formatting and add a continuation only when the final assistant turn cannot resume.
// Outbound module/file tree:
// crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/content.rs
// ├── crates/jcode-provider-anthropic/src/history_repair.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/tool_results.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic/src/messages.rs
// ├── crates/jcode-provider-anthropic/src/cache_prefix_invariant_tests.rs
// ├── crates/jcode-provider-anthropic/src/deferred_tools_tests.rs
// ├── crates/jcode-provider-anthropic/src/duplicate_tool_result_tests.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── crates/jcode-provider-anthropic/src/native_web_search_repair_tests.rs
// ├── crates/jcode-provider-anthropic/src/trailing_assistant_repair_tests.rs
// └── crates/jcode-provider-anthropic/src/wedge_fixture_check.rs
use super::history_repair::*;
use super::tool_results::*;
use super::*;

pub fn format_messages(messages: &[Message], is_oauth: bool) -> Vec<ApiMessage> {
    format_messages_with_tools(messages, is_oauth, &[])
}

/// Like [`format_messages`], rendering `ContentBlock::ToolReference` blocks as
/// native `tool_reference` blocks for tools present in `api_tools`.
///
/// A reference to a tool missing from the request's `tools` array is a hard
/// 400, so references to tools that are no longer available (server
/// disconnected, session resumed elsewhere) are dropped and the tool result
/// keeps its plain text.
pub fn format_messages_with_tools(
    messages: &[Message],
    is_oauth: bool,
    api_tools: &[ApiTool],
) -> Vec<ApiMessage> {
    format_messages_with_native(messages, is_oauth, api_tools, false)
}

/// Like [`format_messages_with_tools`], additionally controlling how stored
/// provider-native blocks ([`ContentBlock::ProviderNative`]) are sent.
///
/// With `native_replay`, Anthropic server tool blocks (`server_tool_use`,
/// `web_search_tool_result`) are replayed verbatim, which the API requires for
/// their encrypted payloads. Without it (the server tool is not attached to this
/// request, or the block came from another provider) they are downgraded to a
/// plain-text summary so the conversation stays valid.
pub fn format_messages_with_native(
    messages: &[Message],
    is_oauth: bool,
    api_tools: &[ApiTool],
    native_replay: bool,
) -> Vec<ApiMessage> {
    use std::collections::HashSet;
    let available: HashSet<&str> = api_tools.iter().map(|tool| tool.name.as_str()).collect();
    // Pre-pass: drop duplicate tool_results for the same tool_use_id.
    //
    // Anthropic rejects the whole request (400 "unexpected `tool_use_id` found
    // in `tool_result` blocks") when a tool_use_id appears twice, because after
    // same-role merging only the first result lines up with the tool_use in the
    // preceding assistant message. Duplicates are produced by the missing
    // tool-output repair racing a still-running tool: the repair inserts a
    // synthetic placeholder result, then the real result lands moments later,
    // and the conversation is permanently unsendable. Prefer the real output
    // over the synthetic placeholder, and otherwise keep the first occurrence.
    // Repair persisted provider-native Anthropic server-tool history before replay.
    // Ordinary ToolUse blocks already have a synthetic-result repair below, but
    // server_tool_use / web_search_tool_result pairs are stored as ProviderNative
    // blocks and therefore need their own recovery path.
    let repaired_messages = repair_dangling_anthropic_server_tools(messages);
    // A duplicated run of history (for example a journal replayed on top of a
    // snapshot that already contained it, #1632) repeats `tool_use` ids. Only
    // the first copy can be answered, so drop the repeats before results are
    // deduplicated; otherwise the second copy is sent with no result after it.
    let repaired_messages = dedupe_tool_uses(&repaired_messages);
    let messages = &dedupe_tool_results(&repaired_messages);
    // Anthropic requires every tool_use to be answered in the very next
    // message. A tool whose result was persisted later (after another turn was
    // written in between, e.g. a reload or a scheduled-task wake-up while tools
    // were still running) leaves the call unanswered where it matters and its
    // result stranded later on, and the request 400s permanently. Move such
    // results up to directly follow their call.
    let messages = &hoist_late_tool_results(messages);

    // First pass: collect all tool_use IDs and tool_result IDs
    let mut tool_use_ids: HashSet<String> = HashSet::new();
    let mut tool_result_ids: HashSet<String> = HashSet::new();

    for msg in messages {
        for block in &msg.content {
            match block {
                ContentBlock::ToolUse { id, .. } => {
                    tool_use_ids.insert(id.clone());
                }
                ContentBlock::ToolResult { tool_use_id, .. } => {
                    tool_result_ids.insert(tool_use_id.clone());
                }
                _ => {}
            }
        }
    }

    // Find dangling tool_uses (no matching tool_result)
    let dangling: HashSet<_> = tool_use_ids.difference(&tool_result_ids).cloned().collect();
    if !dangling.is_empty() {
        jcode_logging::info(&format!(
            "[anthropic] Repairing {} dangling tool_use(s) by injecting synthetic tool_results",
            dangling.len()
        ));
    }

    // Second pass: build messages, injecting synthetic tool_results after assistant messages
    // that have dangling tool_uses
    let mut result: Vec<ApiMessage> = Vec::new();

    for msg in messages {
        let role = match msg.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };

        let mut content = format_content_blocks_with_native(&msg.content, is_oauth, native_replay);
        apply_tool_references(&mut content, &msg.content, is_oauth, &available);

        if !content.is_empty() {
            result.push(ApiMessage {
                role: role.to_string(),
                content,
            });
        }

        // If this is an assistant message with dangling tool_uses, inject synthetic results
        if matches!(msg.role, Role::Assistant) {
            let mut synthetic_results: Vec<ApiContentBlock> = Vec::new();
            for block in &msg.content {
                if let ContentBlock::ToolUse { id, .. } = block
                    && dangling.contains(id)
                {
                    synthetic_results.push(ApiContentBlock::ToolResult {
                        tool_use_id: sanitize_tool_id(id),
                        content: ToolResultContent::Text(
                            "[Session interrupted before tool execution completed]".to_string(),
                        ),
                        is_error: true,
                    });
                }
            }
            if !synthetic_results.is_empty() {
                result.push(ApiMessage {
                    role: "user".to_string(),
                    content: synthetic_results,
                });
            }
        }
    }

    // Third pass: merge consecutive messages of the same role
    // Anthropic API requires strictly alternating user/assistant messages
    let pre_merge_count = result.len();
    let mut merged: Vec<ApiMessage> = Vec::new();
    for msg in result {
        if let Some(last) = merged.last_mut()
            && last.role == msg.role
        {
            last.content.extend(msg.content);
            continue;
        }
        merged.push(msg);
    }

    if merged.len() != pre_merge_count {
        jcode_logging::info(&format!(
            "[anthropic] Merged {} consecutive same-role messages",
            pre_merge_count - merged.len()
        ));
    }

    rewrite_orphaned_tool_results(&mut merged);

    // Anthropic requires every tool_result answering the previous assistant
    // turn to lead the user message. Merging separate tool-result messages can
    // interleave sibling text (for example text moved out of a tool_result by
    // `apply_tool_references` for parallel tool_search calls), which makes the
    // API report later tool_use ids as missing their tool_result. Stable
    // partition so tool_results come first and other blocks keep their order.
    for msg in merged.iter_mut().filter(|m| m.role == "user") {
        let first_non_result = msg
            .content
            .iter()
            .position(|b| !matches!(b, ApiContentBlock::ToolResult { .. }));
        let needs_reorder = first_non_result.is_some_and(|start| {
            msg.content[start..]
                .iter()
                .any(|b| matches!(b, ApiContentBlock::ToolResult { .. }))
        });
        if needs_reorder {
            let (results, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut msg.content)
                .into_iter()
                .partition(|b| matches!(b, ApiContentBlock::ToolResult { .. }));
            msg.content = results;
            msg.content.extend(rest);
        }
    }

    rewrite_orphaned_tool_results(&mut merged);
    answer_unpaired_tool_uses(&mut merged);

    // Anthropic rejects a request whose final message is an assistant turn on
    // models that do not support assistant prefill ("This model does not support
    // assistant message prefill. The conversation must end with a user message.").
    // jcode never intends to prefill, so a trailing assistant turn here is always
    // an upstream accident: the reload auto-resume path starts a turn with empty
    // user content and delivers its continuation as a system reminder, leaving the
    // transcript ending on the interrupted assistant turn. Repair the shape at the
    // last formatting step. See issue #600.
    //
    // Exception: a turn that stopped with `pause_turn` mid server-tool use must
    // be resent exactly as-is so the API can resume it. Those turns end on an
    // assistant message carrying raw server tool blocks.
    if merged
        .last()
        .is_some_and(|last| last.role == "assistant" && !is_paused_server_tool_turn(last))
    {
        jcode_logging::warn(
            "[anthropic] Conversation ended with an assistant message; appending a \
             continuation user turn to avoid a model prefill rejection (400)",
        );
        merged.push(ApiMessage {
            role: "user".to_string(),
            content: vec![ApiContentBlock::Text {
                text: CONTINUATION_USER_TURN.to_string(),
                cache_control: None,
            }],
        });
    }

    // Validate: check each assistant message with tool_use has matching tool_result in next user message
    for (i, msg) in merged.iter().enumerate() {
        if msg.role == "assistant" {
            let tool_uses: Vec<&String> = msg
                .content
                .iter()
                .filter_map(|b| {
                    if let ApiContentBlock::ToolUse { id, .. } = b {
                        Some(id)
                    } else {
                        None
                    }
                })
                .collect();

            if !tool_uses.is_empty() {
                // Check next message
                if let Some(next) = merged.get(i + 1) {
                    if next.role != "user" {
                        jcode_logging::warn(&format!(
                            "[anthropic] Message {} has tool_use but next message is {} (should be user)",
                            i, next.role
                        ));
                    } else {
                        let tool_results: std::collections::HashSet<&String> = next
                            .content
                            .iter()
                            .filter_map(|b| {
                                if let ApiContentBlock::ToolResult { tool_use_id, .. } = b {
                                    Some(tool_use_id)
                                } else {
                                    None
                                }
                            })
                            .collect();

                        for tu_id in &tool_uses {
                            if !tool_results.contains(*tu_id) {
                                jcode_logging::warn(&format!(
                                    "[anthropic] Message {} has tool_use {} but no matching tool_result in message {}",
                                    i,
                                    tu_id,
                                    i + 1
                                ));
                            }
                        }
                    }
                } else {
                    jcode_logging::warn(&format!(
                        "[anthropic] Message {} has tool_use but no next message",
                        i
                    ));
                }
            }
        }
    }

    merged
}

/// True when an assistant message ends on a raw server tool block, i.e. the
/// shape of a provider-native turn paused with `pause_turn`. Anthropic resumes
/// such a turn when it is resent as-is. A turn that searched and then went on to
/// produce text (e.g. interrupted mid-answer) ends on that text instead, and
/// still needs the continuation user turn to avoid a prefill rejection.
fn is_paused_server_tool_turn(message: &ApiMessage) -> bool {
    matches!(message.content.last(), Some(ApiContentBlock::Raw(_)))
}
