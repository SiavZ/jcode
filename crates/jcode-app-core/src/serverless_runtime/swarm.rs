// Purpose: Own tenant-scoped journals, admission leases, worker queues and completion notifications.
// Invariants: Hold the room lease during live work and recover interrupted workers without cross-tenant access.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/hosted_tools.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/registry.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_recovery_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_waits.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/hosted_tools.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests/hosted_workers.rs
// ├── crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
// └── crates/jcode-app-core/src/tool/communicate/transport.rs
//! Gateway-local swarm transport. Only an authenticated turn mints an endpoint.
//! Caller-supplied ids can select members of that endpoint, never a tenant or room.
use super::*;
use crate::protocol::{AgentInfo, AwaitedMemberStatus, Request, ServerEvent};
use crate::tool::{CommunicateTool, Tool, ToolContext, ToolOutput};
use anyhow::{Context, bail, ensure};
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, Weak};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

tokio::task_local! {pub(crate) static HOSTED: Arc<Endpoint>;}

#[derive(Default)]
pub(super) struct Hub {
    rooms: Mutex<HashMap<String, Weak<Room>>>,
    limits: Mutex<HashMap<TenantId, Weak<Semaphore>>>,
}

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    members: BTreeMap<String, AgentInfo>,
    notices: Vec<String>,
    #[serde(default)]
    waits: BTreeMap<String, Wait>,
}
#[path = "swarm_waits.rs"]
mod waits;
use waits::Wait;

struct WorkerActivity {
    call_id: String,
    tool: String,
    intent: String,
}

#[derive(Default)]
struct State {
    saved: Snapshot,
    active: HashMap<String, CancellationToken>,
    // Room-scoped display data, independent of the coordinator's connection.
    live: HashMap<String, Arc<crate::server::CaptureStatus>>,
    // Transient, never journal tool inputs or results.
    activity: HashMap<String, WorkerActivity>,
    queues: HashMap<String, Weak<Mutex<Vec<SoftInterruptMessage>>>>,
}
impl State {
    fn attached(&self, id: &str, queue: &SoftInterruptQueue) -> bool {
        self.queues
            .get(id)
            .is_some_and(|current| current.ptr_eq(&Arc::downgrade(queue)))
    }

    fn member_info(&self, member: &AgentInfo) -> AgentInfo {
        let mut info = member.clone();
        if self.active.contains_key(&member.session_id) {
            info.activity = Some(crate::protocol::SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: self
                    .activity
                    .get(&member.session_id)
                    .map(|a| a.tool.clone()),
            });
        }
        info
    }
}
struct Room {
    root: String,
    store: jcode_serverless::TenantStore,
    path: PathBuf,
    _lease: std::fs::File,
    state: Mutex<State>,
    limit: Arc<Semaphore>,
    spawn_lock: Arc<tokio::sync::Mutex<()>>,
    rescan: tokio::sync::watch::Sender<()>,
}

impl Hub {
    pub(super) fn can_move(&self, scoped: &str) -> bool {
        let rooms = self.rooms.lock().unwrap_or_else(|e| e.into_inner());
        let Some(room) = rooms.get(scoped).and_then(Weak::upgrade) else {
            return false;
        };
        let state = room.state.lock().unwrap_or_else(|e| e.into_inner());
        state.active.is_empty() && state.saved.waits.is_empty()
    }

    fn room(&self, ctx: &TenantContext, session: &str) -> Result<Arc<Room>> {
        ensure!(
            !session.is_empty()
                && session
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "invalid swarm scope"
        );
        let root = ctx.execution_scope(session);
        ensure!(
            !root.starts_with("gateway-swarm:::"),
            "reserved swarm namespace"
        );
        let mut rooms = self
            .rooms
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        if let Some(room) = rooms.get(&root).and_then(Weak::upgrade) {
            return Ok(room);
        }
        rooms.retain(|_, v| v.strong_count() > 0);
        let path = PathBuf::from(format!("swarms/{session}.json"));
        // During rolling deployments an old generation may still own workers.
        // Never mark them interrupted or overwrite their journal while it is live.
        let lease = ctx.store().scoped_lock_file(path.with_extension("lock"))?;
        lease
            .try_lock()
            .context("swarm still running on another gateway generation")?;
        let mut saved: Snapshot = match ctx.store().read_optional(&path)? {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Snapshot::default(),
        };
        // Never replay a side-effecting turn on restart.
        let mut recovered = !saved.waits.is_empty();
        for member in saved.members.values_mut() {
            if member.status.as_deref() == Some("running") {
                recovered = true;
                member.status = Some("failed".into());
                member.latest_completion_report =
                    Some("gateway interrupted; check work before retrying".into());
                saved.notices.push(format!(
                    "{} interrupted by gateway restart",
                    member.session_id
                ));
            }
        }
        let wait_notices = saved.resolve_waits(true);
        saved.notices.extend(wait_notices);
        if recovered {
            ctx.store()
                .replace_scoped(&path, &serde_json::to_vec(&saved)?)?;
        }
        let mut limits = self
            .limits
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        limits.retain(|_, v| v.strong_count() > 0);
        let limit = limits
            .get(ctx.tenant_id())
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| Arc::new(Semaphore::new(8)));
        limits.insert(ctx.tenant_id().clone(), Arc::downgrade(&limit));
        let room = Arc::new(Room {
            root: root.clone(),
            store: ctx.store().clone(),
            path,
            _lease: lease,
            state: Mutex::new(State {
                saved,
                ..Default::default()
            }),
            limit,
            spawn_lock: Default::default(),
            rescan: tokio::sync::watch::channel(()).0,
        });
        rooms.insert(root, Arc::downgrade(&room));
        Ok(room)
    }
    pub(super) fn admission(self: &Arc<Self>) -> jcode_serverless::gateway::TurnAdmission {
        let hub = self.clone();
        Arc::new(move |ctx, session| {
            let hub = hub.clone();
            Box::pin(
                async move { Ok(hub.acquire_room(&ctx, &session).await? as Arc<dyn Send + Sync>) },
            )
        })
    }

    // Keep the admitted turn (and its cancellation signal) alive while workers
    // on the previous gateway finish. Never sleep holding the hub mutex, and
    // never leave a blocking lock acquisition behind on cancellation.
    async fn acquire_room(&self, ctx: &TenantContext, session: &str) -> Result<Arc<Room>> {
        let mut delay = Duration::from_millis(50);
        loop {
            match self.room(ctx, session) {
                Err(e)
                    if matches!(
                        e.downcast_ref::<std::fs::TryLockError>(),
                        Some(std::fs::TryLockError::WouldBlock)
                    ) =>
                {
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(1));
                }
                result => return result,
            }
        }
    }
}

// The shared TUI recognizes single-token senders in completion wakes and DMs.
fn worker_name(member: &AgentInfo) -> String {
    let name: String = member
        .task_label
        .as_deref()
        .unwrap_or("worker")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    if name.is_empty() {
        "worker".into()
    } else {
        name
    }
}

fn deliver(queue: &SoftInterruptQueue, content: String) {
    queue
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(SoftInterruptMessage {
            content,
            images: vec![],
            urgent: false,
            source: SoftInterruptSource::BackgroundTask,
            client_id: None,
        });
}
impl Room {
    fn save(&self, state: &State) -> Result<()> {
        self.store
            .replace_scoped(&self.path, &serde_json::to_vec(&state.saved)?)
    }
    fn attach(&self, id: &str, queue: SoftInterruptQueue) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        if id == self.root {
            if let Some(previous) = state.queues.get(id).and_then(Weak::upgrade) {
                if Arc::ptr_eq(&previous, &queue) {
                    return Ok(());
                }
                self.detach(&mut state, &previous)?;
            }
            for notice in &state.saved.notices {
                deliver(&queue, notice.clone())
            }
        }
        state.queues.insert(id.into(), Arc::downgrade(&queue));
        Ok(())
    }
    // Enqueueing is not delivery: cancellation or the last safe point can
    // leave a report in a queue the next turn will never see. Journal notices
    // until detach and retain exactly the unconsumed ones in queue order.
    fn detach(&self, state: &mut State, queue: &SoftInterruptQueue) -> Result<()> {
        if !state.attached(&self.root, queue) {
            return Ok(()); // An older turn must not detach its replacement.
        }
        state.queues.remove(&self.root);
        // No listener covers the gap between turns. A tool can finish while
        // offline, so its previous intent is no longer reliable on reconnect.
        state.activity.clear();
        let mut delivered = std::mem::take(&mut state.saved.notices);
        if delivered.is_empty() {
            return Ok(());
        }
        // Never journal user interleaves or unrelated background messages.
        // Matching consumes one entry so identical reports survive separately.
        queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|msg| {
                if msg.source == SoftInterruptSource::BackgroundTask
                    && msg.client_id.is_none()
                    && let Some(i) = delivered.iter().position(|text| *text == msg.content)
                {
                    state.saved.notices.push(delivered.swap_remove(i));
                    false
                } else {
                    true
                }
            });
        if !delivered.is_empty() {
            self.save(state)?;
        }
        Ok(())
    }
    fn notify(&self, state: &mut State, notice: String) {
        if state.saved.notices.len() >= 64 {
            state.saved.notices.remove(0);
        }
        if let Some(q) = state.queues.get(&self.root).and_then(Weak::upgrade) {
            deliver(&q, notice.clone())
        }
        state.saved.notices.push(notice);
    }
    fn finish(&self, worker: &str, status: &str, report: String) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        let Some(cancel) = state.active.remove(worker) else {
            return Ok(());
        };
        let status = if cancel.is_cancelled() {
            "stopped"
        } else {
            status
        };
        state.queues.remove(worker);
        state.activity.remove(worker);
        state.live.remove(worker);
        let member = state
            .saved
            .members
            .get_mut(worker)
            .context("unknown worker")?;
        member.status = Some(status.into());
        member.latest_completion_report = Some(report.chars().take(8192).collect());
        let sender = worker_name(member);
        let outcome = match status {
            "completed" => "completed their work.",
            "stopped" => "stopped.",
            _ => "finished with status failed.",
        };
        let report = if report.trim().is_empty() {
            "No report captured."
        } else {
            &report
        };
        self.notify(
            &mut state,
            format!(
                "Agent {sender} {outcome}\n\nFinal response:\n{}",
                report.chars().take(2048).collect::<String>()
            ),
        );
        self.resolve_waits(&mut state);
        self.changed();
        self.save(&state)
    }

    fn changed(&self) {
        crate::bus::Bus::global().publish(crate::bus::BusEvent::TodoStateStored(self.root.clone()));
        self.rescan.send_replace(());
    }
}

struct Coordinator {
    ctx: TenantContext,
    provider: Arc<dyn Provider>,
    vault_sync: jcode_serverless::gateway::LiveVaultSync,
    // Keep the queue alive until detach, even if the agent was cancelled.
    queue: SoftInterruptQueue,
}

pub(crate) struct Endpoint {
    caller: String,
    room: Arc<Room>,
    // Child endpoints do not possess a launch capability.
    launch: Option<Coordinator>,
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Some(coordinator) = &self.launch {
            let mut state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = self.room.detach(&mut state, &coordinator.queue) {
                crate::logging::warn(&format!("gateway swarm notice persistence failed: {e}"));
            }
        }
    }
}

#[path = "swarm_part_01.rs"]
mod dispatch;
#[path = "swarm/hosted_tools.rs"]
mod hosted_tools;
use hosted_tools::SPAWN_INHERITANCE;
#[path = "swarm/registry.rs"]
pub(crate) mod registry;
#[path = "swarm/status.rs"]
mod status;

#[cfg(test)]
#[path = "swarm_recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "swarm_tests.rs"]
mod tests;
