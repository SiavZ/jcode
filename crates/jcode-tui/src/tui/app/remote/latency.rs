// Purpose: Time remote event application for cloud latency reporting.
// Invariants: Return the exact redraw decision and record timing only for recognized event keys.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── crates/jcode-tui/src/tui/cloud_latency.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
// └── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/agent_completion.rs
use super::{App, ServerEvent};
use crate::tui::backend::RemoteEventState;

pub(in crate::tui::app) fn handle_server_event(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
) -> bool {
    let kind = crate::tui::cloud_latency::event_key(&event);
    let started = std::time::Instant::now();
    let redraw = super::server_events::handle_server_event(app, event, remote);
    if let Some((kind, _)) = kind {
        crate::tui::cloud_latency::applied(kind, started, redraw);
    }
    redraw
}
