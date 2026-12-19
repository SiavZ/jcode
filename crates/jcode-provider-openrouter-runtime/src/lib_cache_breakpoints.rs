// Purpose: Mark the last text block of the latest user message containing text.
// Invariants: Preserve existing markers and avoid detaching shared content unless a write is needed.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/lib_cache_breakpoints.rs
// ├── crates/jcode-message-types/src/lib.rs
// └── crates/jcode-provider-openrouter-runtime/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-provider-openrouter-runtime/src/lib_cache_breakpoints.rs
// ├── crates/jcode-provider-openrouter-runtime/src/chat_completion.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// └── crates/jcode-provider-openrouter-runtime/src/openrouter_tests_additional_tests.rs
use super::*;

pub(super) fn add_cache_breakpoint(messages: &mut [Message]) -> bool {
    let mut cache_index = None;
    for (idx, msg) in messages.iter().enumerate().rev() {
        if let Role::User = msg.role
            && msg
                .content
                .iter()
                .any(|b| matches!(b, ContentBlock::Text { .. }))
        {
            cache_index = Some(idx);
            break;
        }
    }

    let Some(idx) = cache_index else {
        return false;
    };

    let msg = &mut messages[idx];
    if let Some(block_index) = msg
        .content
        .iter()
        .rposition(|block| matches!(block, ContentBlock::Text { .. }))
    {
        if matches!(
            &msg.content[block_index],
            ContentBlock::Text {
                cache_control: None,
                ..
            }
        ) && let ContentBlock::Text { cache_control, .. } = &mut msg.content[block_index]
        {
            *cache_control = Some(CacheControl::ephemeral(None));
        }
        return true;
    }

    false
}
