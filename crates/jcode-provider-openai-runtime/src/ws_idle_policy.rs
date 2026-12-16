// Purpose: Decide whether an idle socket needs a health check or reconnect.
// Invariants: Compare elapsed time inclusively. A disabled idle reconnect threshold never forces a reconnect.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// └── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs

use super::*;

pub(super) fn persistent_ws_idle_needs_healthcheck(idle_for: Duration) -> bool {
    idle_for >= Duration::from_secs(WEBSOCKET_PERSISTENT_HEALTHCHECK_IDLE_SECS)
}

pub(super) fn idle_requires_reconnect_with(
    threshold_secs: Option<u64>,
    idle_for: Duration,
) -> bool {
    match threshold_secs {
        Some(secs) => idle_for >= Duration::from_secs(secs),
        None => false,
    }
}

pub(super) fn persistent_ws_idle_requires_reconnect(idle_for: Duration) -> bool {
    idle_requires_reconnect_with(*WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS, idle_for)
}
