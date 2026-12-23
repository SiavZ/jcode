// Purpose: Adapt turn-scoped server events to the client's negotiated identity support.
// Invariants: Preserve modern frames and unwrap nested legacy payloads while suppressing identity-only events.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/transport_events.rs
// └── crates/jcode-protocol/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/transport_events.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// └── crates/jcode-app-core/src/server/client_lifecycle_events.rs
use super::*;

pub(super) fn event_for_transport(
    mut event: ServerEvent,
    supports_turn_identity: bool,
) -> Option<ServerEvent> {
    if supports_turn_identity {
        return Some(event);
    }
    loop {
        event = match event {
            ServerEvent::TurnEvent { event, .. } => *event,
            ServerEvent::TurnStarted { .. } | ServerEvent::TurnState { .. } => return None,
            event => return Some(event),
        };
    }
}
