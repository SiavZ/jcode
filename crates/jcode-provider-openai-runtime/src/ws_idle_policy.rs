// Purpose: Decide whether an idle socket needs a health check or reconnect.
// Invariants: Compare elapsed time inclusively. A disabled idle reconnect threshold never forces a reconnect.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/ws_idle_policy.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/continuation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/socket_state.rs
// └── crates/jcode-provider-openai-runtime/src/ws_keepalive.rs

use std::sync::LazyLock;
use std::time::Duration;

/// Default idle window after which we reconnect instead of reusing the socket.
///
/// Raised from the original 90s. Tearing the socket down loses the server-side
/// `previous_response_id` chain, so the next turn must re-send the full
/// conversation and relies on OpenAI prefix-hash routing, which frequently
/// lands on a cold machine (observed zero cache reads). The lightweight
/// healthcheck ping below (1.5s timeout) is the real liveness probe, so for
/// typical interactive pauses we prefer to confirm-and-reuse the live socket
/// and keep the warm cache. Dead/half-closed sockets are still detected by the
/// ping and reconnect gracefully, and `WEBSOCKET_PERSISTENT_MAX_AGE_SECS` still
/// caps total connection lifetime. Tunable via
/// `JCODE_OPENAI_WS_IDLE_RECONNECT_SECS` (0 disables the idle reconnect entirely,
/// relying solely on the healthcheck + max-age cap).
pub(super) const WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT: u64 = 600; // 10 min
/// If a persistent socket has been idle for a while, send a lightweight ping
/// before reuse so we can proactively detect half-closed connections.
pub(super) const WEBSOCKET_PERSISTENT_HEALTHCHECK_IDLE_SECS: u64 = 15;
/// Keep an otherwise-idle response chain alive while it remains within the
/// configured reuse window. OpenAI commonly closes quiet sockets after roughly
/// 60-90 seconds; waiting until the next user request to ping is therefore too
/// late and forces a cold full-prompt resend.
pub(super) const WEBSOCKET_PERSISTENT_KEEPALIVE_INTERVAL_SECS: u64 = 30;

/// Resolved idle-reconnect threshold (seconds), read once from the environment.
/// `Some(secs)` means reconnect after that idle duration; `None` means never
/// force a reconnect on idle alone (healthcheck + max-age still apply).
static WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS: LazyLock<Option<u64>> = LazyLock::new(|| {
    match jcode_env::var("JCODE_OPENAI_WS_IDLE_RECONNECT_SECS") {
        Ok(raw) => match raw.trim().parse::<u64>() {
            Ok(0) => {
                jcode_base::logging::info(
                    "OpenAI persistent WS idle reconnect disabled (JCODE_OPENAI_WS_IDLE_RECONNECT_SECS=0); relying on healthcheck + max-age",
                );
                None
            }
            Ok(secs) => {
                jcode_base::logging::info(&format!(
                    "OpenAI persistent WS idle reconnect threshold set to {}s (JCODE_OPENAI_WS_IDLE_RECONNECT_SECS)",
                    secs
                ));
                Some(secs)
            }
            Err(_) => {
                jcode_base::logging::info(&format!(
                    "Warning: invalid JCODE_OPENAI_WS_IDLE_RECONNECT_SECS '{}'; using default {}s",
                    raw, WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT
                ));
                Some(WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT)
            }
        },
        Err(_) => Some(WEBSOCKET_PERSISTENT_IDLE_RECONNECT_SECS_DEFAULT),
    }
});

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
