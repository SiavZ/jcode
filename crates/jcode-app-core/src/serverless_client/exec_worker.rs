// Purpose: Preserve the exec worker implementation in bounded source parts.
//! Owns a reverse execution connection for exactly one application session/workspace.
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::task::JoinHandle;

struct Worker(JoinHandle<Result<()>>);
impl Drop for Worker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct State {
    session_id: String,
    working_dir: PathBuf,
    worker: Option<Worker>,
    generation: u64,
    attachment: Option<(String, String)>,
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

    pub(super) fn fork(&self) -> Arc<Self> {
        Self::new(
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .working_dir
                .clone(),
        )
    }

    pub(super) fn set_session_id(&self, session_id: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.session_id != session_id {
            state.worker.take();
            state.attachment = None;
            state.generation = state.generation.wrapping_add(1);
            state.session_id = session_id.to_string();
        }
    }

    pub(super) fn set_working_dir(&self, dir: &Path) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.working_dir != dir {
            state.worker.take();
            state.attachment = None;
            state.generation = state.generation.wrapping_add(1);
            state.working_dir = dir.to_path_buf();
        }
    }

    /// No turn is submitted until the upgrade and local tool registry are ready.
    /// Failed or dead connections are replaced on the next completion attempt.
    #[cfg(test)]
    pub(super) async fn ensure_ready(&self, gateway: &str, grant: &str) -> Result<String> {
        self.ensure_ready_inner(gateway, grant, false).await
    }

    /// A surviving TCP socket can still point to a draining gateway generation.
    /// Attach through the current endpoint before each new turn rather than
    /// discovering missing tools after inference has already started. Never
    /// retry or replay an already submitted turn here.
    pub(super) async fn ensure_ready_for_turn(&self, gateway: &str, grant: &str) -> Result<String> {
        self.ensure_ready_inner(gateway, grant, true).await
    }

    async fn ensure_ready_inner(
        &self,
        gateway: &str,
        grant: &str,
        new_turn: bool,
    ) -> Result<String> {
        let _startup = self.startup.lock().await;
        let (session_id, working_dir, generation) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let same_attachment = state
                .attachment
                .as_ref()
                .is_some_and(|(url, token)| url == gateway && token == grant);
            if !new_turn
                && same_attachment
                && state
                    .worker
                    .as_ref()
                    .is_some_and(|worker| !worker.0.is_finished())
            {
                return Ok(state.session_id.clone());
            }
            // A renewed grant or endpoint is a new connection generation even
            // when an earlier socket still looks live. Never reuse its binding.
            state.worker.take();
            state.attachment = None;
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
        let mut worker = Worker(tokio::spawn(async move {
            crate::tool::remote_exec::connect_worker_to_gateway_ready(
                &gateway,
                &sid,
                &grant,
                Some(&dir),
                client_env,
                Some(ready_tx),
            )
            .await
        }));
        match tokio::time::timeout(std::time::Duration::from_secs(15), ready_rx).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                let outcome = (&mut worker.0)
                    .await
                    .context("execution worker task failed")?;
                outcome.context("execution worker failed before readiness")?;
                anyhow::bail!("execution worker closed before readiness");
            }
            Err(_) => anyhow::bail!("execution worker attachment timed out after 15 seconds"),
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != generation
            || state.session_id != session_id
            || state.working_dir != working_dir
        {
            anyhow::bail!("session or workspace changed during execution worker attachment");
        }
        if worker.0.is_finished() {
            anyhow::bail!("execution worker disconnected before turn submission");
        }
        state.worker = Some(worker);
        state.attachment = Some(attachment);
        Ok(session_id)
    }
}

include!("exec_worker_part_01.rs");
