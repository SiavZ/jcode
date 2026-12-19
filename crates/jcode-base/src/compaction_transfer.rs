// Purpose: Build a portable compaction snapshot for a child session without the original message tail.
// Invariants: Require complete active coverage before transfer and reset the child compacted count to zero.
// Outbound module/file tree:
// crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/compaction/summary_generation.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/compaction_transfer.rs
// ├── crates/jcode-base/src/compaction.rs
// └── crates/jcode-base/src/compaction_budget_tests.rs
use super::*;

pub async fn build_transfer_compaction_state(
    provider: Arc<dyn Provider>,
    messages: Vec<Message>,
    existing_state: Option<crate::session::StoredCompactionState>,
) -> Result<Option<crate::session::StoredCompactionState>> {
    let existing_summary = existing_state.as_ref().map(|state| Summary {
        text: state.summary_text.clone(),
        openai_encrypted_content: state.openai_encrypted_content.clone(),
        covers_up_to_turn: state.covers_up_to_turn,
        original_turn_count: state.original_turn_count,
    });

    if messages.is_empty() {
        return Ok(existing_state.map(|mut state| {
            state.compacted_count = 0;
            state
        }));
    }

    let prior_turns = existing_state
        .as_ref()
        .map(|state| state.original_turn_count.max(state.covers_up_to_turn))
        .unwrap_or(0);
    let active_turns = messages.len();
    let result = generate_compaction_artifact(provider, messages, existing_summary, None).await?;
    // Transfer children receive only the summary, so they cannot retain an omitted suffix.
    anyhow::ensure!(
        result.summarized_messages == active_turns,
        "Transfer summary cannot fit all active messages. Compact the session first."
    );
    let total_turns = prior_turns + active_turns;

    Ok(Some(crate::session::StoredCompactionState {
        summary_text: result.summary_text,
        openai_encrypted_content: result.openai_encrypted_content.map(Into::into),
        covers_up_to_turn: total_turns,
        original_turn_count: total_turns,
        compacted_count: 0,
    }))
}
