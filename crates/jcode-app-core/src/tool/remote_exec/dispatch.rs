// Purpose: Send routed tool calls, background bash and environment probes to the selected execution worker and report the worker used.
// Invariants: A dropped call sends Cancel to the worker, background bash is adopted by the runtime task manager with its timeout, and disconnect errors carry environment guidance.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
use super::*;

/// Observe the live dedicated client in the dispatch pool, without starting a
/// worker or turning an anonymous slot's display label into a machine name.
pub(crate) async fn selected_worker_usage(
    session_id: &str,
    submitting_env: Option<&str>,
) -> (Option<String>, Option<bool>) {
    let client = if session_id.starts_with(SWARM_CHILD_PREFIX) {
        match swarm_target(session_id) {
            Ok(target) => swarm_worker(&target),
            Err(error) => {
                crate::logging::debug(&format!("Swarm usage unavailable: {error}"));
                None
            }
        }
        .map(|(client, _)| client)
    } else {
        CLIENTS
            .lock()
            .await
            .get(session_id)
            .filter(|c| c.alive.load(Ordering::Relaxed) && !c.frames.is_closed())
            .cloned()
    };
    let Some(client) = client else {
        return (None, None);
    };
    let local = submitting_env
        .filter(|id| !id.is_empty())
        .zip(client.client_env.as_deref().filter(|id| !id.is_empty()))
        .map(|(origin, selected)| origin == selected);
    (client.announced_name.clone(), local)
}

/// Prefer the environment selected when the turn finished, but fall back to
/// the one selected at turn start if the device detached mid-turn. Locality is
/// only borrowed from the start snapshot when it names the same environment.
pub(crate) fn merge_worker_usage(
    started: (Option<String>, Option<bool>),
    finished: (Option<String>, Option<bool>),
) -> (Option<String>, Option<bool>) {
    match finished {
        (None, _) => started,
        (Some(name), None) if started.0.as_deref() == Some(name.as_str()) => {
            (Some(name), started.1)
        }
        other => other,
    }
}

/// Tells the worker to stop a call whose runtime future was dropped, for
/// example when the user interrupts a turn.
struct CancelOnDrop {
    client: Arc<Client>,
    id: u64,
    armed: bool,
}
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.client
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.id);
            if self
                .client
                .frames
                .send(Frame::Cancel { id: self.id })
                .is_err()
            {
                crate::logging::debug(&format!(
                    "Execution worker disconnected before cancel {}",
                    self.id
                ));
            }
        }
    }
}

/// Run one routed tool call in the execution environment.
pub(crate) async fn execute(name: &str, input: Value, ctx: &ToolContext) -> Result<ToolOutput> {
    if name == "bash" && input.get("run_in_background").and_then(Value::as_bool) == Some(true) {
        return execute_background(input, ctx).await;
    }
    call(name, input, ctx).await
}

/// `bash` with `run_in_background`: the command runs in the foreground of the
/// worker while the runtime's background manager owns the pending call, so
/// `bg`, completion notices and wakeups all work without leaving the runtime.
async fn execute_background(mut input: Value, ctx: &ToolContext) -> Result<ToolOutput> {
    let flag =
        |key: &str, default: bool| input.get(key).and_then(Value::as_bool).unwrap_or(default);
    let notify = flag("notify", true);
    let wake = flag("wake", notify);
    let notify = notify || wake;
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let display_name =
        crate::util::truncate_str(text("intent").or(text("command")).unwrap_or("bash"), 28)
            .to_string();
    if let Some(fields) = input.as_object_mut() {
        fields.insert("run_in_background".into(), Value::Bool(false));
    }
    let task_ctx = ctx.clone();
    let owner = Arc::new(crate::background::ToolHandoff::default());
    let handle = tokio::spawn(owner.scope(async move {
        let timeout = input.get("timeout").and_then(Value::as_u64);
        let work = call("bash", input, &task_ctx);
        let Some(ms) = timeout else {
            return work.await;
        };
        // Dropping the pending call sends Cancel, even after a worker handoff request.
        tokio::time::timeout(std::time::Duration::from_millis(ms), work)
            .await
            .unwrap_or_else(|_| {
                Ok(ToolOutput::new(crate::tool::bash::timeout_message(ms))
                    .with_metadata(serde_json::json!({"exit_code": 124})))
            })
    }));
    let info = crate::background::global()
        .adopt_handoff(
            Some(owner),
            "bash",
            Some(display_name.clone()),
            &ctx.session_id,
            notify,
            wake,
            handle,
        )
        .await;
    let delivery = crate::tool::background_delivery_notice(wake);
    Ok(ToolOutput::new(format!(
        "Command started in background as requested.\n\nTask ID: {}\nName: {}\n\n{}\n\n{}",
        info.task_id,
        display_name,
        delivery,
        crate::tool::BACKGROUND_WAIT_GUIDANCE
    ))
    .with_metadata(serde_json::json!({"background": true, "task_id": info.task_id})))
}

async fn call(name: &str, input: Value, ctx: &ToolContext) -> Result<ToolOutput> {
    let (client, configured_dir) = client_for(&ctx.session_id).await?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::unbounded_channel();
    client
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, tx);
    let mut guard = CancelOnDrop {
        client: Arc::clone(&client),
        id,
        armed: true,
    };
    let working_dir = configured_dir.or_else(|| ctx.working_dir.clone());
    client
        .frames
        .send(Frame::Call {
            id,
            name: name.into(),
            input,
            session_id: ctx.session_id.clone(),
            message_id: ctx.message_id.clone(),
            tool_call_id: ctx.tool_call_id.clone(),
            working_dir,
            outer_handoff: crate::background::ToolHandoff::current_owner().is_some(),
        })
        .map_err(|_| {
            anyhow::anyhow!(
                "execution worker disconnected.{}",
                env_hint(&ctx.session_id)
            )
        })?;
    let result = loop {
        match rx.recv().await {
            Some(Ok(None)) => {
                crate::background::ToolHandoff::request_handoff();
            }
            Some(Ok(Some(output))) => break Ok(output),
            Some(Err(error)) => break Err(error),
            None => {
                return Err(anyhow::anyhow!(
                    "execution worker disconnected.{}",
                    env_hint(&ctx.session_id)
                ));
            }
        }
    };
    guard.armed = false;
    result.map_err(|e| {
        let text = e.to_string();
        if text.contains("execution worker disconnected") {
            anyhow::anyhow!("{text}.{}", env_hint(&ctx.session_id))
        } else {
            e
        }
    })
}

/// Probe the remote execution environment's OS, arch, hostname, cwd, and git branch.
pub async fn probe_env(session_id: &str, working_dir: Option<PathBuf>) -> Result<WorkerEnvInfo> {
    let (client, configured_dir) = client_for(session_id).await?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    client
        .pending_env
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, tx);
    client
        .frames
        .send(Frame::ProbeEnv {
            id,
            working_dir: configured_dir.or(working_dir),
        })
        .map_err(|_| anyhow::anyhow!("execution worker disconnected"))?;
    rx.await
        .map_err(|_| anyhow::anyhow!("execution worker disconnected"))?
}
