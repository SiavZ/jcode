// Purpose: Build bounded conversation prefixes and emergency summaries with tool names and file references.
// Invariants: Reserve space for instructions and focus before selecting complete messages. Move the cutoff back to retain matching tool calls.
// Outbound module/file tree:
// crates/jcode-compaction-core/src/prompt.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-compaction-core/src/prompt.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-compaction-core/src/tests.rs
// └── crates/jcode-compaction-core/src/tests/prompt.rs
use super::{SUMMARY_PROMPT, Summary, truncate_str_boundary};
use jcode_message_types::{ContentBlock, Message, Role};
use std::collections::HashSet;

pub fn compacted_summary_text_block(summary: &str) -> String {
    format!("## Previous Conversation Summary\n\n{}\n\n---\n\n", summary)
}

pub fn build_compaction_prompt(
    messages: &[Message],
    existing_summary: Option<&Summary>,
    max_prompt_chars: usize,
) -> String {
    build_compaction_prompt_with_coverage(messages, existing_summary, max_prompt_chars, None).0
}

/// Return the prompt and the complete, tool-safe message prefix it represents.
/// An empty prompt means the budget cannot accommodate a summary request.
pub fn build_compaction_prompt_with_coverage(
    messages: &[Message],
    existing_summary: Option<&Summary>,
    max_bytes: usize,
    focus_section: Option<&str>,
) -> (String, usize) {
    let mut instructions = format!("\n\n---\n\n{SUMMARY_PROMPT}");
    if let Some(focus) = focus_section {
        instructions.push_str("\n\n");
        instructions.push_str(focus);
    }
    let Some(budget) = max_bytes.checked_sub(instructions.len()) else {
        return (String::new(), 0);
    };
    let (mut prompt, covered) = conversation_prefix(messages, existing_summary, budget);
    if prompt.len() > budget || (covered == 0 && !messages.is_empty()) {
        return (String::new(), 0);
    }
    prompt.push_str(&instructions);
    (prompt, covered)
}

pub fn build_compaction_conversation_text(
    messages: &[Message],
    existing_summary: Option<&Summary>,
) -> String {
    conversation_prefix(messages, existing_summary, usize::MAX).0
}

fn conversation_prefix(
    messages: &[Message],
    existing_summary: Option<&Summary>,
    budget: usize,
) -> (String, usize) {
    let mut conversation_text = String::new();
    if let Some(summary) = existing_summary {
        conversation_text.push_str("## Previous Summary\n\n");
        conversation_text.push_str(&summary.text);
        conversation_text.push_str("\n\n## New Conversation\n\n");
    }

    let mut starts = Vec::new();
    for msg in messages {
        starts.push(conversation_text.len());
        let role_str = match msg.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        conversation_text.push_str(&format!("**{}:**\n", role_str));
        // Provider-native search call inputs, so a result can name its query.
        let mut native_call_inputs: std::collections::HashMap<String, serde_json::Value> =
            std::collections::HashMap::new();
        for block in &msg.content {
            match block {
                ContentBlock::ProviderNative { provider, item } => {
                    use jcode_message_types::provider_native;
                    let Some(display) = provider_native::provider_native_display(provider, item)
                    else {
                        continue;
                    };
                    if display.output.is_none() {
                        if let Some(input) = display.input {
                            native_call_inputs.insert(display.id, input);
                        }
                        continue;
                    }
                    if let Some(text) = provider_native::provider_native_text_fallback(
                        provider,
                        item,
                        native_call_inputs.get(&display.id),
                    ) {
                        let truncated = if text.len() > 500 {
                            format!("{}... (truncated)", truncate_str_boundary(&text, 500))
                        } else {
                            text
                        };
                        conversation_text.push_str(&format!("[Result: {}]\n", truncated));
                    }
                }
                ContentBlock::Text { text, .. } => {
                    conversation_text.push_str(text);
                    conversation_text.push('\n');
                }
                ContentBlock::ToolUse { name, input, .. } => {
                    conversation_text.push_str(&format!("[Tool: {} - {}]\n", name, input));
                }
                ContentBlock::ToolResult { content, .. } => {
                    let truncated = if content.len() > 500 {
                        format!("{}... (truncated)", truncate_str_boundary(content, 500))
                    } else {
                        content.clone()
                    };
                    conversation_text.push_str(&format!("[Result: {}]\n", truncated));
                }
                ContentBlock::Reasoning { .. }
                | ContentBlock::ReasoningTrace { .. }
                | ContentBlock::AnthropicThinking { .. }
                | ContentBlock::OpenAIReasoning { .. }
                | ContentBlock::ToolReference { .. } => {}
                ContentBlock::Image { .. } => conversation_text.push_str("[Image]\n"),
                ContentBlock::Video { .. } => conversation_text.push_str("[Video]\n"),
                ContentBlock::OpenAICompaction { .. } => {
                    conversation_text.push_str("[OpenAI native compaction]\n")
                }
            }
        }
        conversation_text.push('\n');
        if conversation_text.len() > budget {
            let covered = safe_compaction_cutoff(messages, starts.len() - 1);
            conversation_text.truncate(starts[covered]);
            return (conversation_text, covered);
        }
    }
    (conversation_text, messages.len())
}

/// Find a safe compaction cutoff that does not leave kept tool results without
/// their corresponding tool calls.
pub fn safe_compaction_cutoff(messages: &[Message], initial_cutoff: usize) -> usize {
    let mut cutoff = initial_cutoff.min(messages.len());

    // Track tool call/result ids in the kept portion.
    let mut available_tool_ids = HashSet::new();
    let mut missing_tool_ids = HashSet::new();

    for msg in &messages[cutoff..] {
        for block in &msg.content {
            match block {
                ContentBlock::ToolUse { id, .. } => {
                    available_tool_ids.insert(id.clone());
                    missing_tool_ids.remove(id);
                }
                ContentBlock::ToolResult { tool_use_id, .. }
                    if !available_tool_ids.contains(tool_use_id) =>
                {
                    missing_tool_ids.insert(tool_use_id.clone());
                }
                _ => {}
            }
        }
    }

    if missing_tool_ids.is_empty() {
        return cutoff;
    }

    // Walk backward once, progressively growing the kept suffix until every
    // kept tool result has its matching tool use in the same suffix.
    for (idx, msg) in messages[..cutoff].iter().enumerate().rev() {
        for block in &msg.content {
            match block {
                ContentBlock::ToolUse { id, .. } => {
                    available_tool_ids.insert(id.clone());
                    missing_tool_ids.remove(id);
                }
                ContentBlock::ToolResult { tool_use_id, .. }
                    if !available_tool_ids.contains(tool_use_id) =>
                {
                    missing_tool_ids.insert(tool_use_id.clone());
                }
                _ => {}
            }
        }
        if missing_tool_ids.is_empty() {
            cutoff = idx;
            return cutoff;
        }
    }

    // If we couldn't find every matching tool call, don't compact at all.
    0
}

/// A local checkpoint does not imply that the provider rejected a request.
#[derive(Clone, Copy, Debug)]
pub enum LocalCompactionReason {
    Manual,
    Threshold,
    Critical,
    ContextOverflow,
}

pub fn build_local_summary_text(
    existing_summary: Option<&str>,
    dropped_messages: &[Message],
    reason: LocalCompactionReason,
    pre_tokens: u64,
    token_budget: usize,
) -> String {
    let count = dropped_messages.len();
    let noun = if count == 1 { "message" } else { "messages" };
    let notice = match reason {
        LocalCompactionReason::Manual => format!(
            "Manual checkpoint: the active context omits {count} earlier {noun}. The full transcript is retained."
        ),
        LocalCompactionReason::Threshold => format!(
            "To make room for the next turn, the active context omits {count} earlier {noun}. The full transcript is retained."
        ),
        LocalCompactionReason::Critical => format!(
            "**[Emergency compaction]**: Context usage reached the critical threshold (~{}k tokens). The active context omits {count} earlier {noun}.",
            pre_tokens / 1000,
        ),
        LocalCompactionReason::ContextOverflow => {
            return build_emergency_summary_text(
                existing_summary,
                count,
                pre_tokens,
                token_budget,
                dropped_messages,
            );
        }
    };
    summary_with_hints(existing_summary, notice, dropped_messages)
}

pub fn build_emergency_summary_text(
    existing_summary: Option<&str>,
    dropped_count: usize,
    pre_tokens: u64,
    token_budget: usize,
    dropped_messages: &[Message],
) -> String {
    let reason = if pre_tokens >= token_budget as u64 {
        format!(
            "The conversation had ~{}k tokens which exceeded the {}k limit.",
            pre_tokens / 1000,
            token_budget / 1000,
        )
    } else {
        format!(
            "The conversation had ~{}k tokens when the provider rejected it for context overflow.",
            pre_tokens / 1000,
        )
    };
    let notice = format!(
        "**[Emergency compaction]**: {} messages were dropped to recover from context overflow. {}",
        dropped_count, reason,
    );
    summary_with_hints(existing_summary, notice, dropped_messages)
}

fn summary_with_hints(
    existing_summary: Option<&str>,
    notice: String,
    dropped_messages: &[Message],
) -> String {
    let mut summary_parts = Vec::new();
    if let Some(existing) = existing_summary
        && !existing.is_empty()
    {
        summary_parts.push(existing.to_string());
    }
    summary_parts.push(notice);

    let mut file_mentions = Vec::new();
    let mut tool_names = HashSet::new();
    for msg in dropped_messages {
        collect_summary_hints(msg, &mut tool_names, &mut file_mentions);
    }

    if !tool_names.is_empty() {
        let mut tools: Vec<_> = tool_names.into_iter().collect();
        tools.sort();
        summary_parts.push(format!("Tools used: {}", tools.join(", ")));
    }

    file_mentions.sort();
    file_mentions.dedup();
    if !file_mentions.is_empty() {
        file_mentions.truncate(30);
        summary_parts.push(format!("Files referenced: {}", file_mentions.join(", ")));
    }

    summary_parts.join("\n\n")
}

fn collect_summary_hints(
    msg: &Message,
    tool_names: &mut HashSet<String>,
    file_mentions: &mut Vec<String>,
) {
    for block in &msg.content {
        match block {
            ContentBlock::ToolUse { name, .. } => {
                tool_names.insert(name.clone());
            }
            ContentBlock::Text { text, .. } => {
                extract_file_mentions(text, file_mentions);
            }
            _ => {}
        }
    }
}

pub fn extract_file_mentions(text: &str, file_mentions: &mut Vec<String>) {
    for word in text.split_whitespace() {
        if looks_like_file_reference(word) {
            let cleaned = clean_file_reference(word);
            if !cleaned.is_empty() {
                file_mentions.push(cleaned.to_string());
            }
        }
    }
}

pub fn looks_like_file_reference(word: &str) -> bool {
    (word.contains('/') || word.contains('.'))
        && word.len() > 3
        && word.len() < 120
        && !word.starts_with("http")
        && (word.contains(".rs")
            || word.contains(".ts")
            || word.contains(".py")
            || word.contains(".toml")
            || word.contains(".json")
            || word.starts_with("src/")
            || word.starts_with("./"))
}

pub fn clean_file_reference(word: &str) -> &str {
    word.trim_matches(|c: char| {
        !c.is_alphanumeric() && c != '/' && c != '.' && c != '_' && c != '-'
    })
}
