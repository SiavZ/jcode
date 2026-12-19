// Purpose: Select focused and background polling intervals and check remote frame growth.
// Invariants: The first poll is due immediately and length overflow exceeds the frame limit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/backend_poll_policy.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/backend_poll_policy.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/backend/tests/controls.rs
// ├── crates/jcode-tui/src/tui/backend/tests/frames.rs
// └── crates/jcode-tui/src/tui/backend_protocol_io.rs
// Purpose: Account usage poll intervals and the remote protocol frame size limit.
use super::*;

pub(super) fn account_usage_poll_interval(focused: bool) -> Duration {
    if focused {
        ACCOUNT_USAGE_POLL
    } else {
        ACCOUNT_USAGE_POLL_UNFOCUSED
    }
}

pub(super) fn account_usage_poll_due(
    last_poll: Option<Instant>,
    now: Instant,
    interval: Duration,
) -> bool {
    last_poll.is_none_or(|last| now.saturating_duration_since(last) >= interval)
}

pub(super) fn remote_protocol_frame_exceeds_limit(buffered: usize, incoming: usize) -> bool {
    buffered
        .checked_add(incoming)
        .is_none_or(|total| total > MAX_REMOTE_PROTOCOL_FRAME_BYTES)
}
