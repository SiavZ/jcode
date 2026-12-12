// Purpose: Preserve the swarm implementation in bounded source parts.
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
#[derive(Serialize, Deserialize)]
struct Wait {
    ids: Vec<String>,
    targets: Vec<String>,
    any: bool,
    wake: bool,
}
impl Wait {
    fn satisfied(&self, members: &BTreeMap<String, AgentInfo>) -> bool {
        let mut matches = self.ids.iter().map(|id| {
            members
                .get(id)
                .and_then(|m| m.status.as_ref())
                .is_some_and(|s| self.targets.contains(s))
        });
        if self.any {
            matches.any(|b| b)
        } else {
            matches.all(|b| b)
        }
    }
}
#[derive(Default)]
struct State {
    saved: Snapshot,
    active: HashMap<String, CancellationToken>,
    queues: HashMap<String, Weak<Mutex<Vec<SoftInterruptMessage>>>>,
}
struct Room {
    root: String,
    path: PathBuf,
    _lease: std::fs::File,
    state: Mutex<State>,
    limit: Arc<Semaphore>,
    spawn_lock: tokio::sync::Mutex<()>,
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
            ctx.store.tenant_id() == &ctx.tenant_id
                && !session.is_empty()
                && session
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "invalid swarm scope"
        );
        let root = scoped_session_id(&ctx.tenant_id, session);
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
        let path = ctx.store.resolve(format!("swarms/{session}.json"))?;
        // During rolling deployments an old generation may still own workers.
        // Never mark them interrupted or overwrite their journal while it is live.
        std::fs::create_dir_all(path.parent().context("swarm path has no parent")?)?;
        let lease = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path.with_extension("lock"))?;
        lease
            .try_lock()
            .context("swarm still running on another gateway generation")?;
        let mut saved: Snapshot = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Snapshot::default(),
            Err(e) => return Err(e.into()),
        };
        // Never replay a side-effecting turn on restart.
        for member in saved.members.values_mut() {
            if member.status.as_deref() == Some("running") {
                member.status = Some("failed".into());
                member.detail = Some("gateway interrupted; check work before retrying".into());
                saved.notices.push(format!(
                    "{} interrupted by gateway restart",
                    member.session_id
                ));
            }
        }
        for (id, wait) in std::mem::take(&mut saved.waits) {
            if wait.wake {
                saved.notices.push(format!(
                    "Swarm wait {id} interrupted by gateway restart. Check worker status."
                ));
            }
        }
        let mut limits = self
            .limits
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        limits.retain(|_, v| v.strong_count() > 0);
        let limit = limits
            .get(&ctx.tenant_id)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| Arc::new(Semaphore::new(8)));
        limits.insert(ctx.tenant_id.clone(), Arc::downgrade(&limit));
        let room = Arc::new(Room {
            root: root.clone(),
            path,
            _lease: lease,
            state: Mutex::new(State {
                saved,
                ..Default::default()
            }),
            limit,
            spawn_lock: Default::default(),
        });
        rooms.insert(root, Arc::downgrade(&room));
        Ok(room)
    }
    pub(super) async fn attach(
        &self,
        ctx: &TenantContext,
        session: &str,
        registry: &Registry,
        provider: &Arc<dyn Provider>,
        queue: SoftInterruptQueue,
    ) -> Result<()> {
        let room = self.room(ctx, session)?;
        room.attach(&room.root, queue)?;
        Endpoint {
            caller: room.root.clone(),
            room,
            launch: Some((ctx.clone(), provider.clone())),
        }
        .install(registry)
        .await;
        Ok(())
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
        std::fs::create_dir_all(self.path.parent().context("swarm path has no parent")?)?;
        let tmp = self.path.with_extension("new");
        std::fs::write(&tmp, serde_json::to_vec(&state.saved)?)?;
        std::fs::rename(tmp, &self.path)?;
        Ok(())
    }
    fn attach(&self, id: &str, queue: SoftInterruptQueue) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        state.queues.insert(id.into(), Arc::downgrade(&queue));
        if id == self.root && !state.saved.notices.is_empty() {
            for notice in state.saved.notices.drain(..) {
                deliver(&queue, notice)
            }
            self.save(&state)?;
        }
        Ok(())
    }
    fn notify(&self, state: &mut State, notice: String) {
        if let Some(q) = state.queues.get(&self.root).and_then(Weak::upgrade) {
            deliver(&q, notice)
        } else {
            if state.saved.notices.len() >= 64 {
                state.saved.notices.remove(0);
            }
            state.saved.notices.push(notice);
        }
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
        let saved = &mut state.saved;
        let mut fired = Vec::new();
        saved.waits.retain(|id, wait| {
            let ready = wait.satisfied(&saved.members);
            if ready && wait.wake {
                fired.push(id.clone());
            }
            !ready
        });
        for id in fired {
            self.notify(&mut state, format!("Swarm wait {id} satisfied"));
        }
        self.save(&state)
    }
}

pub(crate) struct Endpoint {
    caller: String,
    room: Arc<Room>,
    // Child endpoints do not possess a launch capability.
    launch: Option<(TenantContext, Arc<dyn Provider>)>,
}
struct HostedTool(Arc<Endpoint>, CommunicateTool);
#[async_trait::async_trait]
impl Tool for HostedTool {
    fn name(&self) -> &str {
        "swarm"
    }
    fn description(&self) -> &str {
        "Gateway swarm. Root can spawn named todo lanes in the attached workspace and stop workers. Use list, status, direct message or await_members. Completion reports reach the running parent or its next turn."
    }
    fn parameters_schema(&self) -> Value {
        let mut schema = self.1.parameters_schema();
        schema["properties"]["action"]["enum"] = serde_json::json!(self.0.actions());
        schema
    }
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        ensure!(ctx.session_id == self.0.caller, "swarm session mismatch");
        let action = input["action"].as_str().context("swarm action required")?;
        ensure!(
            self.0.actions().contains(&action),
            "unsupported hosted swarm action"
        );
        let _guard = if action == "spawn" {
            Some(self.0.room.spawn_lock.lock().await)
        } else {
            None
        };
        HOSTED
            .scope(self.0.clone(), self.1.execute(input, ctx))
            .await
    }
}

include!("swarm_part_01.rs");

include!("swarm_part_02.rs");
