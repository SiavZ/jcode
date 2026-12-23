// Purpose: Track elapsed time and live worker capacity across retries of a single reservation.
// Invariants: Send at most one reminder after five minutes when the swarm tool and a spare lane are available.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_ownership/swarm_nudge.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server_spawn.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_ownership/swarm_nudge.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use crate::message::ToolDefinition;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Bound by the runtime that owns the roster. None means this is not a
/// swarm-capable root or its live worker count is temporarily unavailable.
type ActiveWorkers = Box<dyn Fn() -> Option<usize> + Send + Sync>;

/// Per reservation, not per provider request or per session. A route retry
/// keeps the same timer, but idle time between user turns never counts.
pub(crate) struct SwarmNudge {
    started: tokio::time::Instant,
    active_workers: OnceLock<ActiveWorkers>,
    sent: AtomicBool,
}

impl Default for SwarmNudge {
    fn default() -> Self {
        Self {
            started: tokio::time::Instant::now(),
            active_workers: OnceLock::new(),
            sent: AtomicBool::new(false),
        }
    }
}

impl SwarmNudge {
    pub(crate) fn watch(&self, count: impl Fn() -> Option<usize> + Send + Sync + 'static) {
        self.active_workers.get_or_init(|| Box::new(count));
    }

    pub(in crate::agent) fn take_if_due(&self, session_id: &str, tools: &[ToolDefinition]) -> bool {
        if self.sent.load(Ordering::Relaxed)
            || self.started.elapsed() < Duration::from_secs(5 * 60)
            || !tools.iter().any(|tool| tool.name == "swarm")
        {
            return false;
        }
        let active = match self.active_workers.get() {
            Some(count) => count(),
            None if crate::server_spawn::on_demand_server_spawner_registered() => {
                crate::server::standalone_active_workers(session_id)
            }
            None => None,
        };
        active.is_some_and(|n| n < 2) && !self.sent.swap(true, Ordering::Relaxed)
    }
}
