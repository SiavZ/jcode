// Purpose: Aggregate session state, todo progress and scheduled mobile snapshots.
// Invariants: Exclude workers from the visible list, bound details and expire errors even during quiet periods.
// Outbound module/file tree:
// crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/agents_status/tests.rs
// ├── crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agents_status.rs
// ├── crates/jcode-app-core/src/agents_status/tests.rs
// ├── crates/jcode-app-core/src/agents_status/worker.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/mobile_push/payload.rs
// ├── crates/jcode-app-core/src/mobile_push_tests/payload_tests.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_processing.rs
// ├── crates/jcode-app-core/src/server/client_turn_runner.rs
// └── crates/jcode-app-core/src/server/state.rs
//! Aggregate "many agents" status reporter for the mobile Live Activity.
//!
//! Contract: `~/jcode-mobile/docs/PUSH.md` ("Many agents (v2)"). The server
//! POSTs a full snapshot of this host's non-idle sessions to
//! `{base}/agents/status` on change (debounced), as a heartbeat every
//! [`HEARTBEAT`] while non-empty, and one final empty snapshot. Swarm workers
//! are included. Uses the same opt-out and credentials as mobile pushes, and
//! never blocks a turn.

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const DEBOUNCE: Duration = Duration::from_secs(2);
pub const HEARTBEAT: Duration = Duration::from_secs(5 * 60);
const MAX_SESSIONS: usize = 200;
const TITLE_MAX: usize = 80;
const DETAIL_MAX: usize = 60;
const ERROR_BACKOFF_MIN: Duration = Duration::from_secs(30);
const ERROR_BACKOFF_MAX: Duration = Duration::from_secs(15 * 60);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Unanswered error states drop out of the snapshot after this.
pub const ERROR_TTL: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Running,
    Waiting,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    title: String,
    state: AgentState,
    detail: String,
    since: u64,
    /// Monotonic time the current state began (for error expiry).
    entered: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionStatus {
    pub session_id: String,
    pub title: String,
    pub state: AgentState,
    pub detail: String,
    pub since: u64,
    /// Plan name (todo plan title), when the session has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub todos: Option<TodoProgress>,
}

/// Compact todo progress for the bubble row: `done` completed, `active`
/// in progress, out of `total` (cancelled items excluded).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TodoProgress {
    pub done: u32,
    pub active: u32,
    pub total: u32,
}

impl TodoProgress {
    pub fn from_items(items: &[jcode_task_types::TodoItem]) -> Option<Self> {
        let mut p = Self::default();
        for item in items {
            match item.status.as_str() {
                "cancelled" => continue,
                "completed" => p.done += 1,
                "in_progress" => p.active += 1,
                _ => {}
            }
            p.total += 1;
        }
        (p.total > 0).then_some(p)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub host: String,
    /// Human label for where these sessions run ("Cloud", "XPS 14").
    pub origin: String,
    pub sessions: Vec<SessionStatus>,
}

/// Pure state machine: session states plus debounce/heartbeat scheduling.
#[derive(Debug, Default)]
pub struct Tracker {
    sessions: HashMap<String, Entry>,
    /// Plan name and todo progress, kept across turns.
    plans: HashMap<String, (Option<String>, Option<TodoProgress>)>,
    /// Swarm worker sessions: their coordinator's row covers them.
    workers: std::collections::HashSet<String>,
    /// First unsent change (debounce anchor).
    dirty_since: Option<Instant>,
    last_sent: Option<Instant>,
    /// Whether the last delivered snapshot was non-empty.
    last_sent_nonempty: bool,
    /// Do not send before this (error back-off).
    backoff_until: Option<Instant>,
    backoff: Option<Duration>,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn clip(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= max {
        return one_line;
    }
    let mut out: String = one_line.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

impl Tracker {
    fn mark(&mut self, now: Instant) {
        self.dirty_since.get_or_insert(now);
    }

    fn set(
        &mut self,
        id: &str,
        state: AgentState,
        title: Option<&str>,
        detail: &str,
        now: Instant,
    ) {
        let since = now_unix();
        let mut changed = !self.sessions.contains_key(id);
        let entry = self
            .sessions
            .entry(id.to_string())
            .or_insert_with(|| Entry {
                title: String::new(),
                state,
                detail: String::new(),
                since,
                entered: now,
            });
        if let Some(title) = title {
            let title = clip(title, TITLE_MAX);
            if entry.title != title {
                entry.title = title;
                changed = true;
            }
        }
        if entry.state != state {
            entry.state = state;
            entry.since = since;
            entry.entered = now;
            changed = true;
        }
        let detail = clip(detail, DETAIL_MAX);
        if entry.detail != detail {
            entry.detail = detail;
            changed = true;
        }
        if changed {
            self.mark(now);
        }
    }

    /// Exclude a swarm worker session from the snapshot.
    pub fn mark_worker(&mut self, id: &str, now: Instant) {
        if self.workers.insert(id.to_string()) && self.sessions.contains_key(id) {
            self.mark(now);
        }
    }

    pub fn plan_updated(
        &mut self,
        id: &str,
        plan: Option<&str>,
        todos: Option<TodoProgress>,
        now: Instant,
    ) {
        let value = (plan.map(|p| clip(p, TITLE_MAX)), todos);
        if self.plans.get(id) != Some(&value) {
            self.plans.insert(id.to_string(), value);
            if self.sessions.contains_key(id) {
                self.mark(now);
            }
        }
    }

    pub fn turn_started(&mut self, id: &str, title: &str, now: Instant) {
        self.sessions.remove(id);
        self.set(id, AgentState::Running, Some(title), "", now);
    }

    pub fn tool_started(&mut self, id: &str, tool: &str, now: Instant) {
        if self
            .sessions
            .get(id)
            .is_some_and(|e| e.state == AgentState::Running)
        {
            self.set(id, AgentState::Running, None, tool, now);
        }
    }

    pub fn tool_done(&mut self, id: &str, now: Instant) {
        if self.sessions.contains_key(id) {
            self.set(id, AgentState::Running, None, "", now);
        }
    }

    pub fn waiting(&mut self, id: &str, detail: &str, now: Instant) {
        self.set(id, AgentState::Waiting, None, detail, now);
    }

    pub fn turn_finished(&mut self, id: &str, error: Option<&str>, now: Instant) {
        match error {
            Some(detail) => self.set(id, AgentState::Error, None, detail, now),
            None => {
                if self.sessions.remove(id).is_some() {
                    self.mark(now);
                }
            }
        }
    }

    pub fn session_closed(&mut self, id: &str, now: Instant) {
        self.plans.remove(id);
        self.workers.remove(id);
        if self.sessions.remove(id).is_some() {
            self.mark(now);
        }
    }

    /// Drop error states older than [`ERROR_TTL`].
    pub fn expire(&mut self, now: Instant) {
        let before = self.sessions.len();
        self.sessions.retain(|_, e| {
            e.state != AgentState::Error || now.saturating_duration_since(e.entered) < ERROR_TTL
        });
        if self.sessions.len() != before {
            self.mark(now);
        }
    }

    fn next_expiry(&self) -> Option<Instant> {
        self.sessions
            .values()
            .filter(|e| e.state == AgentState::Error)
            .map(|e| e.entered + ERROR_TTL)
            .min()
    }

    pub fn snapshot(&self, host: &str) -> Snapshot {
        let mut sessions: Vec<SessionStatus> = self
            .sessions
            .iter()
            .filter(|(id, _)| !self.workers.contains(*id))
            .map(|(id, e)| {
                // An absent entry means no plan has been published for this session.
                let (plan, todos) = match self.plans.get(id) {
                    Some(value) => value.clone(),
                    None => (None, None),
                };
                SessionStatus {
                    session_id: id.clone(),
                    title: e.title.clone(),
                    state: e.state,
                    detail: e.detail.clone(),
                    since: e.since,
                    plan,
                    todos,
                }
            })
            .collect();
        let rank = |s: AgentState| match s {
            AgentState::Waiting => 0,
            AgentState::Error => 1,
            AgentState::Running => 2,
        };
        sessions.sort_by(|a, b| {
            rank(a.state)
                .cmp(&rank(b.state))
                .then(b.since.cmp(&a.since))
                .then(a.session_id.cmp(&b.session_id))
        });
        sessions.truncate(MAX_SESSIONS);
        Snapshot {
            host: host.to_string(),
            origin: crate::mobile_push::origin_label().to_string(),
            sessions,
        }
    }

    /// When the next send is due, or `None` if nothing to send.
    pub fn next_due(&self) -> Option<Instant> {
        let due = match (self.dirty_since, self.last_sent) {
            (Some(dirty), _) => Some(dirty + DEBOUNCE),
            (None, Some(last)) if self.last_sent_nonempty || !self.sessions.is_empty() => {
                Some(last + HEARTBEAT)
            }
            (None, None) if !self.sessions.is_empty() => Some(Instant::now()),
            _ => None,
        };
        let due = due.map(|due| match self.backoff_until {
            Some(b) if b > due => b,
            _ => due,
        });
        match (due, self.next_expiry()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Take a snapshot if a send is due at `now`.
    pub fn take_due(&mut self, host: &str, now: Instant) -> Option<Snapshot> {
        self.expire(now);
        if self.next_due()? > now {
            return None;
        }
        Some(self.snapshot(host))
    }

    pub fn record_result(&mut self, snapshot: &Snapshot, ok: bool, now: Instant) {
        if ok {
            self.dirty_since = None;
            self.last_sent = Some(now);
            self.last_sent_nonempty = !snapshot.sessions.is_empty();
            self.backoff = None;
            self.backoff_until = None;
        } else {
            let next = self
                .backoff
                .map(|b| (b * 2).min(ERROR_BACKOFF_MAX))
                .unwrap_or(ERROR_BACKOFF_MIN);
            self.backoff = Some(next);
            self.backoff_until = Some(now + next);
        }
    }

    /// Back off without counting an error (e.g. no registered devices).
    pub fn suppress_until(&mut self, until: Instant) {
        self.backoff_until = Some(until);
    }
}
mod worker;
#[cfg(test)]
use worker::host_source;
pub(crate) use worker::plan_title;
pub use worker::{
    host_id, load_plan_from_disk, mark_worker, sanitize_host, session_closed, todos_updated,
    tool_done, tool_started, turn_finished, turn_started, waiting,
};
#[cfg(test)]
mod tests;
