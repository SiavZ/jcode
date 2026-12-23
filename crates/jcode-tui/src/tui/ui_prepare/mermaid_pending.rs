// Purpose: Track the first message that still waits for a diagram, so that its rows are built again.
// Invariants: Joining bodies keeps the earliest pending message.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// └── crates/jcode-tui-messages/src/prepared.rs
use super::*;

/// Stamp `prepared` with the deferred-mermaid staleness marker: `Some(epoch)`
/// when any wrapped line is the "rendering mermaid diagram..." placeholder
/// (a background render is still in flight), `None` otherwise. `epoch_before`
/// must be the deferred-render epoch read *before* the markdown was rendered,
/// so a render completing mid-build immediately reads as stale.
pub(super) fn stamp_mermaid_pending(prepared: &mut PreparedMessages, epoch_before: u64) {
    prepared.mermaid_pending_epoch = prepared
        .wrapped_lines
        .iter()
        .any(markdown::line_is_mermaid_pending_placeholder)
        .then_some(epoch_before);
}

/// Merge the pending stamp of a reused base with a freshly rendered part.
/// Keeps the earliest epoch so staleness is never masked.
pub(super) fn merge_mermaid_pending(
    base: Option<u64>,
    fresh_lines_pending: bool,
    epoch_before: u64,
) -> Option<u64> {
    let fresh = fresh_lines_pending.then_some(epoch_before);
    match (base, fresh) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Transcript message index owning the first deferred-mermaid pending
/// placeholder line, for cutting a stale base at a message boundary. `None`
/// when no pending line exists.
pub(super) fn first_mermaid_pending_message(prepared: &PreparedMessages) -> Option<usize> {
    let line_idx = prepared
        .wrapped_lines
        .iter()
        .position(markdown::line_is_mermaid_pending_placeholder)?;
    Some(
        prepared
            .message_boundaries
            .partition_point(|boundary| boundary.wrapped_len <= line_idx),
    )
}
