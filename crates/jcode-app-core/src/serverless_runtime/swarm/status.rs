// Purpose: Bind the coordinator queue, check membership and report live worker activity.
// Invariants: Only the currently attached coordinator may mutate shared observations.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/hosted_tools.rs
// └── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
use super::*;

impl Endpoint {
    pub(super) fn coordinator(
        room: Arc<Room>,
        ctx: TenantContext,
        provider: Arc<dyn Provider>,
        queue: SoftInterruptQueue,
    ) -> Result<Self> {
        room.attach(&room.root, queue.clone())?;
        Ok(Self {
            caller: room.root.clone(),
            room,
            launch: Some(Coordinator {
                ctx,
                provider,
                vault_sync: jcode_serverless::gateway::LiveVaultSync::capture(),
                queue,
            }),
        })
    }

    pub(super) fn current_coordinator(&self, state: &State) -> bool {
        self.launch
            .as_ref()
            .is_some_and(|coordinator| state.attached(&self.room.root, &coordinator.queue))
    }

    pub(in crate::serverless_runtime) fn active_workers_for_root(&self) -> Option<usize> {
        let state = match self.room.state.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::WouldBlock) => return None,
            Err(std::sync::TryLockError::Poisoned(_)) => {
                crate::logging::debug("Skipping worker count: swarm lock poisoned");
                return None;
            }
        };
        self.current_coordinator(&state)
            .then_some(state.active.len())
    }

    // The bus is process-wide. Only show events from active members of this
    // authenticated room. Late results must not clear a newer tool's intent.
    pub(in crate::serverless_runtime) fn tool_activity(
        &self,
        event: &crate::bus::ToolEvent,
    ) -> bool {
        let mut state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if !self.current_coordinator(&state) || !state.active.contains_key(&event.session_id) {
            return false;
        }
        if matches!(event.status, crate::bus::ToolStatus::Running) {
            let intent = event
                .intent
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&event.tool_name)
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(120)
                .collect();
            state.activity.insert(
                event.session_id.clone(),
                WorkerActivity {
                    call_id: event.tool_call_id.clone(),
                    tool: event.tool_name.clone(),
                    intent,
                },
            );
            true
        } else if state
            .activity
            .get(&event.session_id)
            .is_some_and(|a| a.call_id == event.tool_call_id)
        {
            state.activity.remove(&event.session_id);
            true
        } else {
            false
        }
    }

    pub(in crate::serverless_runtime) fn clear_activity(&self) {
        let mut state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.current_coordinator(&state) {
            state.activity.clear();
        }
    }

    pub(in crate::serverless_runtime) fn statuses(&self) -> BTreeMap<String, String> {
        let state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .saved
            .members
            .iter()
            .filter_map(|(id, m)| {
                let mut status = m.status.clone()?;
                if status == "running"
                    && let Some(activity) = state.activity.get(id)
                {
                    status = format!("running:{}", activity.intent);
                }
                Some((id.clone(), status))
            })
            .collect()
    }

    pub(in crate::serverless_runtime) fn live_statuses(
        &self,
    ) -> BTreeMap<String, crate::protocol::SwarmLiveStatus> {
        let state = self.room.state.lock().unwrap_or_else(|e| e.into_inner());
        if !self.current_coordinator(&state) {
            return BTreeMap::new();
        }
        state
            .live
            .iter()
            .map(|(id, status)| {
                let mut live = status.snapshot();
                if let Some(activity) = state.activity.get(id) {
                    live.phase = "running_tool".into();
                    live.tool_name = Some(activity.tool.clone());
                    if activity.intent != activity.tool {
                        live.tool_intent = Some(activity.intent.clone());
                    }
                }
                (id.clone(), live)
            })
            .collect()
    }

    pub(super) fn check(&self, caller: &str, root: bool) -> Result<()> {
        let state = self
            .room
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("swarm lock poisoned"))?;
        ensure!(
            self.caller == caller
                && ((caller == self.room.root && self.current_coordinator(&state))
                    || (!root
                        && state
                            .active
                            .get(caller)
                            .is_some_and(|token| !token.is_cancelled()))),
            "unauthorized swarm request"
        );
        Ok(())
    }
}
