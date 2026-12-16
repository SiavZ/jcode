// Purpose: Preserve the worker implementation in bounded source parts.
//! Worker side of the remote execution seam: serve tool calls, hooks and env
//! probes inside the execution environment.

use super::*;

/// Serve tool calls from `reader`, answering on `writer`, until EOF.
///
/// This unbound command transport does not accept inference requests.
pub async fn run_worker<R, W>(reader: R, writer: W) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    run_worker_inner(reader, writer, true).await
}

pub(super) async fn run_worker_inner<R, W>(
    reader: R,
    writer: W,
    set_global_worker_mode: bool,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    run_worker_bound(reader, writer, set_global_worker_mode, None, None).await
}

/// Run a routed call so Alt+B/Ctrl+B can hand it off to the background.
///
/// For hosted (serverless) sessions the agent loop lives in the gateway, so
/// the local agent never registers the call it is "awaiting". Without this,
/// the server answered every background request with "No running tool to
/// move to background" while e.g. a long `bg wait` blocked the turn.
async fn execute_backgroundable(
    registry: &Registry,
    name: String,
    input: serde_json::Value,
    ctx: ToolContext,
) -> Result<ToolOutput> {
    let session_id = ctx.session_id.clone();
    let Some(signal) = crate::server::background_tool_signal_for_session(&session_id) else {
        return registry.execute_local(&name, input, ctx).await;
    };
    let display_name = input
        .get("intent")
        .and_then(|v| v.as_str())
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .map(|s| crate::util::truncate_str(&s, 28).to_string());
    let call_id = ctx.tool_call_id.clone();
    let registry = registry.clone();
    let tool_name = name.clone();
    let notify = input.get("notify").and_then(Value::as_bool).unwrap_or(true);
    let wake = input.get("wake").and_then(Value::as_bool).unwrap_or(notify);
    let owner = Arc::new(crate::background::ToolHandoff::default());
    let requested = owner.request_signal();
    let call = async move { registry.execute_local(&tool_name, input, ctx).await };
    let work = if name == "bash" {
        tokio::spawn(owner.scope(call))
    } else {
        tokio::spawn(call)
    };
    let mut work = tokio_util::task::AbortOnDropHandle::new(work);
    signal.reset();
    let running = crate::running_tool_registry::register(&session_id, &call_id, &name);
    let manual = tokio::select! {
        biased;
        res = &mut work => return res.context("Tool task panicked")?,
        _ = signal.notified() => true,
        _ = requested.notified() => false,
    };
    drop(running);
    signal.reset();
    let (notify, wake, reason) = if manual {
        (true, false, "by user request")
    } else {
        (notify || wake, wake, "after its foreground timeout")
    };
    let info = crate::background::global()
        .adopt_handoff(
            Some(owner),
            &name,
            display_name,
            &session_id,
            notify,
            wake,
            work.detach(),
        )
        .await;
    Ok(ToolOutput::new(format!(
        "Tool '{name}' was moved to background {reason} (task_id: {}).\n\n{}",
        info.task_id,
        crate::tool::BACKGROUND_WAIT_GUIDANCE
    ))
    .with_metadata(serde_json::json!({"background": true, "task_id": info.task_id})))
}

// Abort all child work even when the owner is dropped or a read fails.
#[derive(Default)]
struct WorkerTasks(Vec<tokio::task::AbortHandle>);

impl Drop for WorkerTasks {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

async fn run_worker_bound<R, W>(
    reader: R,
    mut writer: W,
    set_global_worker_mode: bool,
    binding: Option<(String, Option<PathBuf>)>,
    ready: Option<oneshot::Sender<()>>,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    if set_global_worker_mode {
        WORKER_MODE.store(true, Ordering::Relaxed);
    }
    let registry = Registry::new(Arc::new(NoModel)).await;
    let (results, mut outgoing) = mpsc::unbounded_channel::<Frame>();
    let mut write_task = tokio::spawn(async move {
        while let Some(frame) = outgoing.recv().await {
            let Ok(mut line) = serde_json::to_string(&frame) else {
                continue;
            };
            line.push('\n');
            if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });

    let _writer_guard = WorkerTasks(vec![write_task.abort_handle()]);
    let mut tasks = WorkerTasks::default();
    if let Some(ready) = ready {
        ready
            .send(())
            .map_err(|()| anyhow::anyhow!("worker startup cancelled"))?;
    }
    let mut running: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
    let mut lines = BufReader::new(reader).lines();
    loop {
        let line = tokio::select! {
            line = lines.next_line() => line?,
            result = &mut write_task => {
                result.context("execution worker writer task failed")?;
                anyhow::bail!("execution worker writer disconnected");
            }
        };
        let Some(line) = line else { break };
        running.retain(|_, task| !task.is_finished());
        match serde_json::from_str::<Frame>(&line) {
            Ok(Frame::Call {
                id,
                name,
                input,
                session_id,
                message_id,
                tool_call_id,
                working_dir,
                outer_handoff,
            }) => {
                let (session_id, working_dir) =
                    binding.clone().unwrap_or((session_id, working_dir));
                let results = results.clone();
                let registry = registry.clone();
                let task = tokio::spawn(async move {
                    let outcome = if ROUTED.contains(&name.as_str()) {
                        let ctx = ToolContext {
                            session_id,
                            message_id,
                            tool_call_id,
                            working_dir,
                            stdin_request_tx: None,
                            graceful_shutdown_signal: None,
                            execution_mode: ToolExecutionMode::AgentTurn,
                        };
                        if outer_handoff {
                            let owner = Arc::new(crate::background::ToolHandoff::default());
                            let requested = owner.request_signal();
                            let call = owner.scope(registry.execute_local(&name, input, ctx));
                            tokio::pin!(call);
                            tokio::select! {
                                biased;
                                result = &mut call => result,
                                _ = requested.notified() => {
                                    if results.send(Frame::HandoffRequest { id }).is_err() { return; }
                                    call.await
                                }
                            }
                        } else {
                            execute_backgroundable(&registry, name.clone(), input, ctx).await
                        }
                    } else {
                        Err(anyhow::anyhow!(
                            "tool `{name}` does not run in the execution environment"
                        ))
                    };
                    let frame = match outcome {
                        Ok(output) => Frame::Result {
                            id,
                            output: output.output,
                            title: output.title,
                            metadata: output.metadata,
                            images: output
                                .images
                                .into_iter()
                                .map(|image| WireImage {
                                    media_type: image.media_type,
                                    data: image.data,
                                    label: image.label,
                                })
                                .collect(),
                            error: None,
                        },
                        Err(error) => Frame::Result {
                            id,
                            output: String::new(),
                            title: None,
                            metadata: None,
                            images: Vec::new(),
                            error: Some(format!("{error:#}")),
                        },
                    };
                    if results.send(frame).is_err() {
                        crate::logging::debug(&format!(
                            "Execution worker output closed for call {id}"
                        ));
                    }
                });
                tasks.0.retain(|task| !task.is_finished());
                tasks.0.push(task.abort_handle());
                running.insert(id, task.abort_handle());
            }
            Ok(Frame::Infer {
                id,
                binding: capability,
                messages,
                tools,
                system,
            }) => {
                let results = results.clone();
                let session = binding.as_ref().map(|(session, _)| session.clone());
                let task = tokio::spawn(async move {
                    let result = async {
                        anyhow::ensure!(
                            session.is_some() && !capability.trim().is_empty(),
                            "inference requires a bound reverse worker"
                        );
                        let provider = crate::serverless_client::bound_inference_provider(
                            &capability,
                            session.as_deref().context("missing worker session")?,
                        )?;
                        let mut stream =
                            provider.complete(&messages, &tools, &system, None).await?;
                        use futures::StreamExt;
                        while let Some(event) = stream.next().await {
                            results
                                .send(Frame::InferEvent {
                                    id,
                                    event: Box::new(event?),
                                })
                                .map_err(|_| anyhow::anyhow!("inference writer disconnected"))?;
                        }
                        Ok::<_, anyhow::Error>(())
                    }
                    .await;
                    if results
                        .send(Frame::InferEnd {
                            id,
                            error: result.err().map(|error| format!("{error:#}")),
                        })
                        .is_err()
                    {
                        crate::logging::debug("Inference writer closed before completion");
                    }
                });
                tasks.0.retain(|task| !task.is_finished());
                tasks.0.push(task.abort_handle());
                running.insert(id, task.abort_handle());
            }
            Ok(Frame::Cancel { id }) => {
                if let Some(task) = running.remove(&id) {
                    task.abort();
                }
            }
            Ok(Frame::ProbeEnv { id, working_dir }) => {
                let results = results.clone();
                let working_dir = binding
                    .as_ref()
                    .map(|(_, dir)| dir.clone())
                    .unwrap_or(working_dir);
                let task = tokio::spawn(async move {
                    let info = collect_worker_env(working_dir).await;
                    if results.send(Frame::EnvInfo { id, info }).is_err() {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                });
                tasks.0.retain(|task| !task.is_finished());
                tasks.0.push(task.abort_handle());
            }
            Ok(Frame::RunHook {
                id,
                command,
                stdin_json,
                working_dir,
                timeout_ms,
            }) => {
                let working_dir = binding
                    .as_ref()
                    .map(|(_, dir)| dir.clone())
                    .unwrap_or(working_dir);
                let results = results.clone();
                let task = tokio::spawn(async move {
                    let outcome =
                        execute_worker_hook(&command, &stdin_json, working_dir, timeout_ms).await;
                    if results.send(Frame::HookResult { id, outcome }).is_err() {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                });
                tasks.0.retain(|task| !task.is_finished());
                tasks.0.push(task.abort_handle());
                running.insert(id, task.abort_handle());
            }
            Ok(
                Frame::HandoffRequest { .. }
                | Frame::Result { .. }
                | Frame::InferEvent { .. }
                | Frame::InferEnd { .. }
                | Frame::EnvInfo { .. }
                | Frame::HookResult { .. }
                | Frame::OutputChunk { .. },
            )
            | Err(_) => {}
        }
    }
    for task in running.into_values() {
        task.abort();
    }
    // Probes are tasks too. EOF must not leave them holding the writer open.
    for task in &tasks.0 {
        task.abort();
    }
    drop(results);
    write_task
        .await
        .map_err(|error| anyhow::anyhow!("Execution worker writer task failed: {error}"))?;
    Ok(())
}

pub(super) async fn collect_worker_env(working_dir: Option<PathBuf>) -> WorkerEnvInfo {
    let dir = working_dir.or_else(|| match std::env::current_dir() {
        Ok(dir) => Some(dir),
        Err(error) => {
            crate::logging::warn(&format!("Could not determine worker directory: {error}"));
            None
        }
    });
    let hostname = match jcode_env::var("HOSTNAME") {
        Ok(name) if !name.trim().is_empty() => Some(name),
        Err(error) if !matches!(error, std::env::VarError::NotPresent) => {
            crate::logging::warn(&format!("Invalid worker HOSTNAME: {error}"));
            None
        }
        _ => match std::fs::read_to_string("/etc/hostname") {
            Ok(name) => Some(name.trim().to_string()).filter(|name| !name.is_empty()),
            Err(error) => {
                crate::logging::debug(&format!("Worker hostname file unavailable: {error}"));
                None
            }
        },
    };
    let git_branch = if let Some(ref dir) = dir {
        match jcode_env::tokio_command("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(dir)
            .output()
            .await
        {
            Ok(output) if output.status.success() => {
                Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
                    .filter(|branch| !branch.is_empty())
            }
            Ok(output) => {
                crate::logging::debug(&format!(
                    "Worker directory has no git branch: {}",
                    output.status
                ));
                None
            }
            Err(error) => {
                crate::logging::debug(&format!("Worker git probe failed: {error}"));
                None
            }
        }
    } else {
        None
    };
    WorkerEnvInfo {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        hostname,
        working_dir: dir,
        git_branch,
    }
}

// The caller keeps the leader unreaped until output is drained, so its PID
// cannot be recycled while this guard can still signal the group.
#[cfg(unix)]
struct HookGroup(Option<tokio::process::Child>);

#[cfg(unix)]
impl Drop for HookGroup {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take()
            && let Some(id) = child.id()
        {
            if let Err(error) = jcode_sys::kill_group(id as i32, libc::SIGKILL)
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                crate::logging::warn("Could not terminate remote hook process group");
            }
            // Aborting the request drops its future. Keep an explicit waiter:
            // Tokio orphan cleanup need not run while a peer hook stays live.
            tokio::spawn(async move {
                if child.wait().await.is_err() {
                    crate::logging::warn("Could not reap remote hook process");
                }
            });
        }
    }
}

include!("worker_part_01.rs");
