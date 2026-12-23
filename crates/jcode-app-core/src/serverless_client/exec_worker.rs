// Purpose: Bind an execution workspace and local tool worker to a gateway session.
// Invariants: Fence attachment by generation and bound draining workers without evicting accepted calls.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-base/src/message.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio_util [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker/drain_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// └── crates/jcode-app-core/src/serverless_client/inference.rs
//! Owns a reverse execution connection for exactly one application session/workspace.
use crate::tool::remote_exec::{
    ReceiptImages, WorkerLifecycle, connect_worker_to_gateway_controlled,
};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

// Bound even rapid rotations with long-running calls on every socket. Refuse a
// saturated turn before submission rather than drop an outstanding receipt.
const MAX_DRAINING_WORKERS: usize = 32;

struct Worker {
    task: AbortOnDropHandle<Result<()>>,
    retire: CancellationToken,
    images: Arc<ReceiptImages>,
    // Progress polling may have overtaken a buffered SSE update. Keep the
    // sequence and display name tied to this attachment, never a fork or reload.
    machine: Option<(u64, String)>,
}

enum Attach<'a> {
    Reuse,
    NewTurn,
    Recover { session: &'a str, generation: u64 },
}

struct State {
    session_id: String,
    working_dir: PathBuf,
    worker: Option<Worker>,
    draining: Vec<AbortOnDropHandle<Result<()>>>,
    generation: u64,
    attachment: Option<(String, String)>,
}

impl State {
    fn abort_workers(&mut self) {
        self.worker = None;
        self.draining.clear();
        self.attachment = None;
    }
}

pub(super) struct ExecutionWorker {
    pub(super) client_env: uuid::Uuid,
    state: Mutex<State>,
    startup: tokio::sync::Mutex<()>,
}

impl ExecutionWorker {
    pub(super) fn new(working_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            client_env: uuid::Uuid::new_v4(),
            state: Mutex::new(State {
                session_id: format!("sess_{}", uuid::Uuid::new_v4()),
                working_dir,
                worker: None,
                draining: Vec::new(),
                generation: 0,
                attachment: None,
            }),
            startup: tokio::sync::Mutex::new(()),
        })
    }

    pub(super) fn generation(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
    }

    pub(super) fn session_binding(&self) -> (String, u64) {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.session_id.clone(), state.generation)
    }

    pub(super) fn machine(&self) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let worker = state.worker.as_ref()?;
        let (_, name) = worker.machine.as_ref()?;
        (!worker.task.is_finished() && !name.is_empty()).then(|| name.clone())
    }

    pub(super) fn take_images(
        &self,
        call: &crate::message::ToolCall,
        receipt: &str,
    ) -> Vec<crate::tool::ToolImage> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .worker
            .as_ref()
            .map_or_else(Vec::new, |w| w.images.take(call, receipt))
    }

    pub(super) fn observe_execution(&self, generation: u64, progress: &super::Progress) {
        use super::Progress;
        let update = match progress {
            Progress::Handoff => None,
            Progress::Snapshot(frame) | Progress::Delta { frame, .. } => {
                let Some(name) = frame.execution_machine.as_ref() else {
                    return;
                };
                Some((frame.seq, name))
            }
            Progress::Connection(..) => return,
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation {
            return;
        }
        let Some(worker) = state.worker.as_mut() else {
            return;
        };
        match update {
            None => worker.machine = None,
            Some((seq, name))
                if worker
                    .machine
                    .as_ref()
                    .is_none_or(|(prior, _)| *prior < seq) =>
            {
                worker.machine = Some((seq, name.clone()));
            }
            _ => {}
        }
    }

    pub(super) fn fork(&self) -> Arc<Self> {
        Self::new(
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .working_dir
                .clone(),
        )
    }

    pub(super) fn set_session_id(&self, session_id: &str) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.session_id == session_id {
            return false;
        }
        state.abort_workers();
        state.generation = state.generation.wrapping_add(1);
        state.session_id = session_id.to_string();
        true
    }

    pub(super) fn set_working_dir(&self, dir: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.working_dir != dir {
            state.abort_workers();
            state.generation = state.generation.wrapping_add(1);
            state.working_dir = dir.to_path_buf();
        }
    }

    /// Recheck after a capability probe or account sync. A dead connection
    /// can still be safely replaced before submitting the request.
    pub(super) async fn ensure_ready(&self, gateway: &str, grant: &str) -> Result<String> {
        self.ensure_ready_inner(gateway, grant, Attach::Reuse).await
    }

    /// A surviving TCP socket can still point to a draining gateway generation.
    /// Attach through the current endpoint before each new turn rather than
    /// discovering missing tools after inference has already started. Never
    /// retry or replay an already submitted turn here.
    pub(super) async fn ensure_ready_for_turn(&self, gateway: &str, grant: &str) -> Result<String> {
        self.ensure_ready_inner(gateway, grant, Attach::NewTurn)
            .await
    }

    /// The gateway may still be waiting for this device for its next tool.
    /// Never put an old turn's grant back after a rebind, or replace a live
    /// socket that might be delivering a receipt for work already dispatched.
    pub(super) async fn reconnect_pending(
        &self,
        gateway: &str,
        grant: &str,
        session: &str,
        generation: u64,
    ) -> Result<()> {
        self.ensure_ready_inner(
            gateway,
            grant,
            Attach::Recover {
                session,
                generation,
            },
        )
        .await
        .map(|_| ())
    }

    async fn ensure_ready_inner(
        &self,
        gateway: &str,
        grant: &str,
        mode: Attach<'_>,
    ) -> Result<String> {
        let _startup = self.startup.lock().await;
        let (session_id, working_dir, generation) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let same_attachment = state
                .attachment
                .as_ref()
                .is_some_and(|(url, token)| url == gateway && token == grant);
            if let Attach::Recover {
                session,
                generation,
            } = mode
            {
                anyhow::ensure!(
                    same_attachment
                        && state.generation == generation
                        && state.session_id == session,
                    "original execution workspace is no longer attached"
                );
            }
            let new_turn = matches!(mode, Attach::NewTurn);
            state.draining.retain(|task| !task.is_finished());
            state.worker.take_if(|worker| worker.task.is_finished());
            if !same_attachment {
                // A renewed grant or endpoint revokes every prior generation.
                state.abort_workers();
            } else if !new_turn && state.worker.is_some() {
                return Ok(state.session_id.clone());
            } else if new_turn {
                anyhow::ensure!(
                    state.worker.is_none() || state.draining.len() < MAX_DRAINING_WORKERS,
                    "too many execution workers still returning results before turn submission"
                );
                if let Some(worker) = state.worker.take() {
                    worker.retire.cancel();
                    state.draining.push(worker.task);
                }
                // Keep the binding even if the next upgrade fails. A later
                // change of grant/URL must still revoke these retiring tasks.
            }
            (
                state.session_id.clone(),
                state.working_dir.clone(),
                state.generation,
            )
        };
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let gateway = gateway.to_string();
        let grant = grant.to_string();
        let attachment = (gateway.clone(), grant.clone());
        let sid = session_id.clone();
        let dir = working_dir.clone();
        let client_env = self.client_env;
        let retire = CancellationToken::new();
        let images = Arc::new(ReceiptImages::default());
        let lifecycle = WorkerLifecycle {
            ready: Some(ready_tx),
            retire: retire.clone(),
            images: Some(images.clone()),
        };
        let mut task = AbortOnDropHandle::new(tokio::spawn(async move {
            connect_worker_to_gateway_controlled(
                &gateway,
                &sid,
                &grant,
                Some(&dir),
                client_env,
                lifecycle,
            )
            .await
        }));
        match tokio::time::timeout(std::time::Duration::from_secs(15), ready_rx).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                let outcome = (&mut task).await.context("execution worker task failed")?;
                outcome.context("execution worker failed before readiness")?;
                anyhow::bail!("execution worker closed before readiness");
            }
            Err(error) => {
                return Err(error)
                    .context("execution worker attachment timed out after 15 seconds");
            }
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation
            || state.session_id != session_id
            || state.working_dir != working_dir
        {
            anyhow::bail!("session or workspace changed during execution worker attachment");
        }
        if task.is_finished() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotConnected,
                "execution worker disconnected before turn submission",
            )
            .into());
        }
        state.worker = Some(Worker {
            task,
            retire,
            images,
            machine: None,
        });
        state.attachment = Some(attachment);
        Ok(session_id)
    }
}

#[cfg(test)]
#[path = "exec_worker_part_01.rs"]
mod tests;
