// Purpose: Estimate active context, reconcile provider cache counters and build semantic excerpts for compaction.
// Invariants: Charge flat costs for images and encrypted summaries. Add cache counters only for disjoint accounting.
// Outbound module/file tree:
// crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-compaction-core/src/image_rejection_tests.rs
// ├── crates/jcode-compaction-core/src/prompt.rs
// ├── crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-compaction-core/src/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-usage-types/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/accounting.rs
// ├── crates/jcode-base/src/compaction/background.rs
// ├── crates/jcode-base/src/compaction/persistence_tests.rs
// ├── crates/jcode-base/src/compaction/recovery.rs
// ├── crates/jcode-base/src/compaction/recovery_tests.rs
// ├── crates/jcode-base/src/compaction/strategy.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/compaction_budget_tests.rs
// ├── crates/jcode-base/src/compaction_native_usage_tests.rs
// ├── crates/jcode-base/src/compaction_tests.rs
// ├── crates/jcode-base/src/compaction_tests_additional_tests.rs
// ├── crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/provider/dispatch.rs
// ├── crates/jcode-base/src/provider/dispatch_estimation_tests.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session_tests/tool_image_decay.rs
// ├── crates/jcode-compaction-core/src/prompt.rs
// ├── crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-compaction-core/src/tests/prompt.rs
// ├── crates/jcode-tui/src/tui/app/compaction_notice_tests.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/tests.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/model_context_compaction_retry.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/session_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost/call_settlement.rs
// ├── crates/jcode-tui/src/tui/app/turn_usage_tests/accepted_prompts.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
#![deny(unsafe_code)]
use jcode_message_types::{ContentBlock, Message};
use jcode_usage_types::InputTokenAccounting;
use std::hash::{Hash, Hasher};

mod prompt;
mod recovery;
pub use prompt::*;
pub use recovery::*;

/// Default token budget (200k tokens - matches Claude's actual context limit)
pub const DEFAULT_TOKEN_BUDGET: usize = 200_000;

/// Trigger compaction at this percentage of budget
pub const COMPACTION_THRESHOLD: f32 = 0.80;

/// If context is above this threshold when compaction starts, do a synchronous
/// hard-compact (drop old messages) so the API call doesn't fail.
pub const CRITICAL_THRESHOLD: f32 = 0.95;

/// Minimum threshold for manual compaction (can compact at any time above this)
pub const MANUAL_COMPACT_MIN_THRESHOLD: f32 = 0.10;

/// Keep this many recent turns verbatim (not summarized)
pub const RECENT_TURNS_TO_KEEP: usize = 10;

/// Absolute minimum turns to keep during emergency compaction
pub const MIN_TURNS_TO_KEEP: usize = 2;

/// Max chars for a single tool result during emergency truncation
pub const EMERGENCY_TOOL_RESULT_MAX_CHARS: usize = 4000;

/// Max chars to keep for an inline image payload during emergency recovery.
/// Images are usually base64 screenshots; at hard-threshold time the useful
/// state should be represented by nearby tool text/summary, not by replaying a
/// huge raw image in the recent tail.
pub const EMERGENCY_IMAGE_MAX_CHARS: usize = 1024;

/// Approximate maximum request body size (in base64 characters) we aim to keep
/// the transcript under when recovering from a provider "request too large" /
/// 413 payload error. Anthropic rejects requests whose serialized body exceeds
/// roughly 32 MB; this distinct failure mode is driven almost entirely by inline
/// base64 images, which the normal token-budget accounting deliberately
/// undercounts (see `IMAGE_TOKEN_COST`). We target a conservative budget well
/// under the hard provider cap so a single retry reliably fits.
pub const PAYLOAD_IMAGE_CHAR_BUDGET: usize = 12 * 1024 * 1024;

/// Approximate chars per token for estimation
pub const CHARS_PER_TOKEN: usize = 4;

/// Approximate token cost charged for a single inline image.
///
/// Image content blocks carry base64-encoded payloads that are often hundreds
/// of kilobytes. Counting that raw base64 length as message text (len / 4)
/// massively overestimates the real context cost: providers tokenize images by
/// resolution, not by transport-encoded byte length, and a typical screenshot
/// costs on the order of ~1-2k tokens regardless of base64 size. Using the raw
/// length caused the token estimate to balloon far above the real
/// provider-observed input, spuriously tripping the compaction threshold and
/// driving repeated back-to-back ("triple") compactions that could not bring
/// the estimate down because the images stayed in the recent kept turns.
///
/// We charge a flat, slightly conservative per-image token budget instead.
pub const IMAGE_TOKEN_COST: usize = 1_600;

/// Approximate token cost charged for an OpenAI native compaction payload.
///
/// The payload is opaque ciphertext whose length bears no relation to the
/// tokens the provider replays: a 1.1M-char payload was observed costing far
/// less than 30k tokens while `len / 4` reported ~285k, so compaction appeared
/// to *grow* the context. Charge a flat, conservative budget instead.
pub const OPENAI_COMPACTION_TOKEN_COST: usize = 8_000;

/// Fixed token overhead for system prompt + tool definitions.
/// These are not counted in message content but do count toward the context limit.
/// Estimated conservatively: ~8k tokens for system prompt + ~10k for 50+ tools.
pub const SYSTEM_OVERHEAD_TOKENS: usize = 18_000;

/// Rolling window size for token history (proactive/semantic modes)
pub const TOKEN_HISTORY_WINDOW: usize = 20;

/// Maximum characters to embed per message (first N chars capture semantic content)
pub const EMBED_MAX_CHARS_PER_MSG: usize = 512;

/// Rolling window of per-turn embeddings used for topic-shift detection
pub const EMBEDDING_HISTORY_WINDOW: usize = 10;

/// Per-manager semantic embedding cache capacity.
pub const SEMANTIC_EMBED_CACHE_CAPACITY: usize = 256;

pub const SUMMARY_PROMPT: &str = r#"Summarize our conversation so you can continue this work later.

Write in natural language with these sections:
- **Context:** What we're working on and why (1-2 sentences)
- **What we did:** Key actions taken, files changed, problems solved
- **Current state:** What works, what's broken, what's next
- **User preferences:** Specific requirements or decisions they made

Be concise but preserve important details. You can search the full conversation later if you need exact error messages or code snippets."#;

/// A completed summary covering turns up to a certain point
#[derive(Debug, Clone)]
pub struct Summary {
    pub text: String,
    pub openai_encrypted_content: Option<std::sync::Arc<str>>,
    pub covers_up_to_turn: usize,
    pub original_turn_count: usize,
}

/// Event emitted when compaction is applied
#[derive(Debug, Clone)]
pub struct CompactionEvent {
    pub trigger: String,
    pub pre_tokens: Option<u64>,
    pub post_tokens: Option<u64>,
    pub tokens_saved: Option<u64>,
    pub duration_ms: Option<u64>,
    pub messages_dropped: Option<usize>,
    pub messages_compacted: Option<usize>,
    pub summary_chars: Option<usize>,
    pub active_messages: Option<usize>,
}

/// What happened when ensure_context_fits was called
#[derive(Debug, Clone, PartialEq)]
pub enum CompactionAction {
    /// Nothing needed, context is fine.
    None,
    /// Background summarization started.
    BackgroundStarted { trigger: String },
    /// Emergency hard compact performed. Contains number of messages dropped.
    HardCompacted(usize),
}

/// Stats about compaction state
#[derive(Debug, Clone)]
pub struct CompactionStats {
    pub total_turns: usize,
    pub active_messages: usize,
    pub has_summary: bool,
    pub is_compacting: bool,
    pub token_estimate: usize,
    pub effective_tokens: usize,
    pub observed_input_tokens: Option<u64>,
    pub context_usage: f32,
}

pub fn truncate_str_boundary(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut end = max_bytes.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

pub fn mean_embedding(embeddings: &[&Vec<f32>], dim: usize) -> Vec<f32> {
    let mut mean = vec![0f32; dim];
    for emb in embeddings {
        for (i, v) in emb.iter().enumerate() {
            if i < dim {
                mean[i] += v;
            }
        }
    }
    let n = embeddings.len().max(1) as f32;
    for v in &mut mean {
        *v /= n;
    }
    let norm: f32 = mean.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut mean {
            *v /= norm;
        }
    }
    mean
}

pub fn message_char_count(msg: &Message) -> usize {
    content_char_count(&msg.content)
}

pub fn content_char_count(content: &[ContentBlock]) -> usize {
    content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text, .. } => text.len(),
            ContentBlock::Reasoning { text } => text.len(),
            ContentBlock::ReasoningTrace { text } => text.len(),
            ContentBlock::AnthropicThinking {
                thinking,
                signature,
            } => thinking.len() + signature.len(),
            ContentBlock::OpenAIReasoning {
                id,
                summary,
                encrypted_content,
                status,
            } => {
                id.len()
                    + summary.iter().map(String::len).sum::<usize>()
                    + encrypted_content.as_ref().map(String::len).unwrap_or(0)
                    + status.as_ref().map(String::len).unwrap_or(0)
            }
            ContentBlock::ToolUse { input, .. } => input.to_string().len() + 50,
            ContentBlock::ToolResult { content, .. } => content.len() + 20,
            // Charge a flat token cost for images instead of the raw base64
            // payload length. See IMAGE_TOKEN_COST: counting base64 length here
            // overestimates context by ~100x and triggers spurious repeated
            // compactions.
            ContentBlock::Image { .. } | ContentBlock::Video { .. } => {
                IMAGE_TOKEN_COST * CHARS_PER_TOKEN
            }
            ContentBlock::OpenAICompaction { .. } => OPENAI_COMPACTION_TOKEN_COST * CHARS_PER_TOKEN,
            // The provider expands a reference into the full definition, but
            // that definition is already accounted for by the tool catalog.
            ContentBlock::ToolReference { tool_name, .. } => tool_name.len() + 20,
            // Search results are billed as input tokens on replay; the raw JSON
            // (mostly encrypted page content) is a reasonable size proxy.
            ContentBlock::ProviderNative { item, .. } => item.to_string().len(),
        })
        .sum()
}

pub fn summary_payload_char_count(summary: &Summary) -> usize {
    summary
        .openai_encrypted_content
        .as_ref()
        .map(|_| OPENAI_COMPACTION_TOKEN_COST * CHARS_PER_TOKEN)
        .unwrap_or_else(|| summary.text.len())
}

pub fn estimate_compaction_tokens(
    summary: Option<&Summary>,
    active_message_chars: usize,
    token_budget: usize,
) -> usize {
    let summary_chars = summary.map(summary_payload_char_count).unwrap_or(0);
    estimate_compaction_tokens_from_chars(summary_chars + active_message_chars, token_budget)
}

/// Best-effort context size (tokens) from a provider usage report.
///
/// Providers disagree on what `input_tokens` means:
/// - **Split accounting** (Anthropic-style): `input_tokens` is only the
///   *uncached* remainder; cache reads/writes are separate counters, so the
///   real context size is `input + cache_read + cache_creation`.
/// - **Subset accounting** (OpenAI-style): `input_tokens` (`prompt_tokens`)
///   already includes cached tokens; `cached_tokens` is a subset and must NOT
///   be added again.
///
/// The sidebar and compaction manager must agree on prompt size (issue #441).
pub fn effective_context_tokens_from_usage(
    provider_name: &str,
    input_tokens: u64,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
) -> u64 {
    let read = cache_read_input_tokens.unwrap_or(0);
    let write = cache_creation_input_tokens.unwrap_or(0);
    match native_accounting(provider_name, input_tokens, read, write) {
        InputTokenAccounting::Inclusive => input_tokens,
        InputTokenAccounting::Disjoint => input_tokens.saturating_add(read).saturating_add(write),
    }
}

/// The exact transport table first, then upstream's transport keywords, then
/// the counter-shape heuristic for transports that declare neither.
fn native_accounting(
    provider_name: &str,
    input: u64,
    read: u64,
    write: u64,
) -> InputTokenAccounting {
    InputTokenAccounting::for_provider(provider_name)
        .or_else(|| {
            jcode_message_types::cache::input_includes_cache(provider_name).map(|inclusive| {
                if inclusive {
                    InputTokenAccounting::Inclusive
                } else {
                    InputTokenAccounting::Disjoint
                }
            })
        })
        .unwrap_or_else(|| {
            InputTokenAccounting::for_native_usage(provider_name, input, read, write)
        })
}

/// Accounting needs a valid full prompt, not the saturated context gauge.
/// In particular a cache subset larger than an inclusive prompt is invalid.
pub fn checked_prompt_tokens(
    provider_name: &str,
    input_tokens: u64,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
) -> Option<u64> {
    let mut usage = jcode_message_types::cache::PromptUsage::new(
        provider_name,
        input_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
    );
    if let Some(accounting) = InputTokenAccounting::for_provider(provider_name) {
        usage.inclusive = Some(accounting == InputTokenAccounting::Inclusive);
    }
    usage.checked_tokens()
}

/// Uncached input from a provider usage report, using the same split/subset
/// rule as [`effective_context_tokens_from_usage`]: subset (OpenAI-style)
/// inputs drop the cache counters they contain, split inputs already exclude them.
pub fn uncached_input_tokens_from_usage(
    provider_name: &str,
    input_tokens: u64,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
) -> u64 {
    let read = cache_read_input_tokens.unwrap_or(0);
    let write = cache_creation_input_tokens.unwrap_or(0);
    let accounting = native_accounting(provider_name, input_tokens, read, write);
    accounting.uncached_input(input_tokens, read, write)
}

/// Previously reusable cache boundary, not the full context size. With split
/// accounting the uncached input tail was never written and cannot be expected
/// as a cache read on the next request. Cache creations, however, are reusable.
pub fn reusable_cache_tokens_from_usage(
    provider_name: &str,
    input_tokens: u64,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
) -> u64 {
    let read = cache_read_input_tokens.unwrap_or(0);
    let write = cache_creation_input_tokens.unwrap_or(0);
    match native_accounting(provider_name, input_tokens, read, write) {
        InputTokenAccounting::Inclusive => input_tokens,
        InputTokenAccounting::Disjoint => read.saturating_add(write),
    }
}

pub fn estimate_compaction_tokens_from_chars(total_chars: usize, token_budget: usize) -> usize {
    let msg_tokens = total_chars / CHARS_PER_TOKEN;
    // Add overhead for system prompt + tool definitions, which are not in the
    // message list but do count toward the context limit. Scale the overhead to
    // the budget so tests with tiny budgets aren't affected.
    let overhead = if token_budget >= DEFAULT_TOKEN_BUDGET / 2 {
        SYSTEM_OVERHEAD_TOKENS
    } else {
        0
    };
    msg_tokens + overhead
}

pub fn semantic_goal_text(messages: &[Message]) -> String {
    let mut text = String::new();
    for msg in messages {
        for block in &msg.content {
            match block {
                ContentBlock::Text {
                    text: block_text, ..
                } => push_semantic_excerpt(&mut text, block_text, 200),
                ContentBlock::ToolResult { content, .. } => {
                    push_semantic_excerpt(&mut text, content, 100)
                }
                _ => {}
            }
        }
    }
    text
}

pub fn semantic_message_text(msg: &Message) -> String {
    let mut text = String::new();
    for block in &msg.content {
        if let ContentBlock::Text {
            text: block_text, ..
        } = block
        {
            push_semantic_excerpt(&mut text, block_text, EMBED_MAX_CHARS_PER_MSG);
        }
    }
    text
}

pub fn push_semantic_excerpt(target: &mut String, source: &str, max_chars: usize) {
    if source.is_empty() {
        return;
    }
    if !target.is_empty() {
        target.push(' ');
    }
    target.extend(source.chars().take(max_chars));
}

pub fn semantic_cache_key(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "image_rejection_tests.rs"]
mod image_rejection_tests;
