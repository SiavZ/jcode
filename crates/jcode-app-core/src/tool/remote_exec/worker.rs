//! Worker side of the remote execution seam: serve tool calls, hooks and env
//! probes inside the execution environment.

use super::*;
use tokio_util::sync::CancellationToken;

/// Retirement is only for a turn rotation within one unchanged binding. The
/// owner still cancels the whole connection by dropping its task on revocation.
#[derive(Default)]
pub(crate) struct WorkerLifecycle {
    pub(crate) ready: Option<oneshot::Sender<()>>,
    pub(crate) retire: CancellationToken,
    pub(crate) images: Option<Arc<ReceiptImages>>,
}

/// Serve tool calls from `reader`, answering on `writer`, until EOF.
///
/// This unbound command transport cannot handle inference or video requests.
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
    run_worker_bound(
        reader,
        writer,
        set_global_worker_mode,
        None,
        WorkerLifecycle::default(),
    )
    .await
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

pub(super) async fn run_worker_bound<R, W>(
    reader: R,
    writer: W,
    set_global_worker_mode: bool,
    binding: Option<(String, Option<PathBuf>)>,
    lifecycle: WorkerLifecycle,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    if set_global_worker_mode {
        WORKER_MODE.store(true, Ordering::Relaxed);
    }
    let registry = Registry::new(Arc::new(NoModel)).await;
    let (results, outgoing) = mpsc::unbounded_channel::<Frame>();
    let mut write_task = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(
        transport::write_frames(writer, outgoing),
    ));
    let mut tasks = tokio::task::JoinSet::<u64>::new();
    let mut seen = std::collections::HashSet::new();
    let callbacks = worker_callbacks::ReturnPaths::default();
    if let Some(ready) = lifecycle.ready {
        ready
            .send(())
            .map_err(|()| anyhow::anyhow!("worker startup cancelled"))?;
    }
    let mut running: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
    let mut reader = BufReader::new(reader);
    let mut draining = false;
    let mut deadline = std::pin::pin!(tokio::time::sleep(TOOL_REPLY_TIMEOUT));
    loop {
        // Pin across task completions. Recreating a partially read frame here
        // could discard its prefix or accidentally accept a different request.
        let mut next = std::pin::pin!(transport::read_frame(&mut reader));
        let frame = loop {
            if draining && tasks.is_empty() {
                // Joining a request only means its reply was queued. Close the
                // last sender and let write_frames flush through the old socket.
                drop(results);
                return tokio::time::timeout_at(deadline.deadline(), write_task)
                    .await
                    .context("execution worker drain timed out")?
                    .context("execution worker writer task failed")?;
            }
            tokio::select! {
                biased;
                _ = lifecycle.retire.cancelled(), if !draining => {
                    draining = true;
                    deadline.as_mut().reset(tokio::time::Instant::now() + TOOL_REPLY_TIMEOUT);
                }
                _ = &mut deadline, if draining => anyhow::bail!("execution worker drain timed out"),
                result = &mut write_task => {
                    result.context("execution worker writer task failed")??;
                    anyhow::bail!("execution worker writer disconnected");
                }
                Some(result) = tasks.join_next(), if !tasks.is_empty() => match result {
                    Ok(id) => { running.remove(&id); }
                    Err(err) if err.is_cancelled() => {}
                    Err(err) => return Err(err).context("execution worker request task failed"),
                },
                frame = &mut next => break frame?,
            }
        };
        let Some(frame) = frame else { break };
        if let Some(id) = frame.request_id() {
            // Check at admission too: retirement can race a ready frame. Only
            // cancels and inference receipts for existing RPCs may still pass.
            if lifecycle.retire.is_cancelled() {
                continue;
            }
            // IDs may arrive out of order under parallel dispatch. Retain the
            // ledger after completion and cancellation, not just while running.
            anyhow::ensure!(
                id != 0 && seen.len() < 1_000_000 && seen.insert(id),
                "duplicate or invalid worker request ID"
            );
        }
        match frame {
            Frame::Call {
                id,
                name,
                input,
                session_id,
                message_id,
                tool_call_id,
                working_dir,
                outer_handoff,
            } => {
                let session_bound = working_dir.is_none()
                    && binding
                        .as_ref()
                        .is_some_and(|(bound, _)| bound == &session_id);
                // Swarm children share this socket, not their parent's transcript.
                let images = lifecycle
                    .images
                    .as_ref()
                    .filter(|_| {
                        name == "read"
                            && binding.as_ref().is_some_and(|(bound, _)| {
                                bound == &session_id
                                    || session_id
                                        .split_once("::")
                                        .is_some_and(|(_, sid)| sid == bound)
                            })
                    })
                    .cloned();
                let (session_id, working_dir) =
                    binding.clone().unwrap_or((session_id, working_dir));
                let results = results.clone();
                let registry = registry.clone();
                let task = tasks.spawn(async move {
                    let outcome = if name == video::METHOD {
                        video::sample_on_worker(session_bound, input).await
                    } else if name == speech::METHOD && session_bound {
                        crate::tool::sdk::execute_jarvis_speech(&session_id, input).await
                    } else if ROUTED.contains(&name.as_str()) {
                        let ctx = ToolContext {
                            session_id,
                            message_id,
                            tool_call_id,
                            working_dir,
                            stdin_request_tx: None,
                            graceful_shutdown_signal: None,
                            execution_mode: ToolExecutionMode::AgentTurn,
                        };
                        let call_id = images.as_ref().map(|_| ctx.tool_call_id.clone());
                        let result = if outer_handoff {
                            let owner = Arc::new(crate::background::ToolHandoff::default());
                            let requested = owner.request_signal();
                            let call = owner.scope(registry.execute_local(&name, input, ctx));
                            tokio::pin!(call);
                            tokio::select! {
                                biased;
                                result = &mut call => result,
                                _ = requested.notified() => {
                                    if results.send(Frame::HandoffRequest { id }).is_err() { return id; }
                                    call.await
                                }
                            }
                        } else {
                            execute_backgroundable(&registry, name.clone(), input, ctx).await
                        };
                        if let (Some(images), Some(id), Ok(output)) = (images, call_id, &result) {
                            images.remember(id, output);
                        }
                        result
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
                    id
                });
                running.insert(id, task);
            }
            Frame::Infer {
                id,
                binding: capability,
                messages,
                tools,
                system,
                callback_v1,
            } => {
                let callbacks = callbacks.clone();
                let results = results.clone();
                // Claim the coordinator generation in frame order, not in task
                // scheduling order. Even a cancelled, unpolled root starts empty.
                let bound = match &binding {
                    Some((session, _)) if !capability.trim().is_empty() => {
                        crate::serverless_client::bound_inference_provider(
                            &capability,
                            session,
                            callback_v1.is_some_and(|mode| mode.coordinator),
                        )
                    }
                    _ => Err(anyhow::anyhow!("inference requires a bound reverse worker")),
                };
                let task = tasks.spawn(async move {
                    let result: Result<_> = async {
                        let (provider, observer) = bound?;
                        if let Some(mode) = callback_v1 {
                            anyhow::ensure!(
                                mode.owns_loop == provider.owns_agent_loop()
                                    && mode.handles_tools == provider.handles_tools_internally(),
                                "worker provider ownership changed before inference"
                            );
                        } else {
                            anyhow::ensure!(
                                !provider.handles_tools_internally() || provider.owns_agent_loop(),
                                "worker native callbacks require an upgraded gateway"
                            );
                        }
                        let outbound =
                            crate::message::video::for_provider(&messages, provider.as_ref())?;
                        let stream = provider.complete(&outbound, &tools, &system, None).await?;
                        // Only observe the bound provider's own stream, never a gateway receipt.
                        let observe = observer.observe(provider.as_ref());
                        let stream = Box::pin(futures::StreamExt::inspect(stream, observe));
                        callbacks
                            .forward(id, provider.as_ref(), callback_v1, stream, &results)
                            .await?;
                        Ok(observer)
                    }
                    .await;
                    let send_end = |error| results.send(Frame::InferEnd { id, error }).is_ok();
                    let sent = match result {
                        Ok(observer) => observer.finish(|| send_end(None)),
                        Err(error) => send_end(Some(format!("{error:#}"))),
                    };
                    if !sent {
                        crate::logging::debug("Inference writer closed before completion");
                    }
                    id
                });
                running.insert(id, task);
            }
            Frame::Cancel { id } => {
                if let Some(task) = running.remove(&id) {
                    task.abort();
                }
            }
            Frame::ProbeEnv { id, working_dir } => {
                let results = results.clone();
                let working_dir = binding
                    .as_ref()
                    .map(|(_, dir)| dir.clone())
                    .unwrap_or(working_dir);
                let task = tasks.spawn(async move {
                    let info = collect_worker_env(working_dir).await;
                    if results.send(Frame::EnvInfo { id, info }).is_err() {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                    id
                });
                running.insert(id, task);
            }
            Frame::RunHook {
                id,
                command,
                stdin_json,
                working_dir,
                timeout_ms,
            } => {
                let working_dir = binding
                    .as_ref()
                    .map(|(_, dir)| dir.clone())
                    .unwrap_or(working_dir);
                let results = results.clone();
                let task = tasks.spawn(async move {
                    let outcome =
                        execute_worker_hook(&command, &stdin_json, working_dir, timeout_ms).await;
                    if results.send(Frame::HookResult { id, outcome }).is_err() {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                    id
                });
                running.insert(id, task);
            }
            Frame::InferReceipt {
                id,
                request_id,
                content,
                is_error,
            } => {
                callbacks.deliver(id, request_id, content, is_error)?;
            }
            // Includes HandoffRequest: only the worker sends it, never the runtime.
            _ => anyhow::bail!("unexpected reply on worker request channel"),
        }
    }
    // Dropping JoinSet and the writer also covers malformed frames, task
    // panics, transport errors and owner cancellation, including pending probes.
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

impl Registry {
    /// Execute a tool in this process with no hooks, policy, telemetry or
    /// context guard. The runtime applies all of those around the remote call.
    async fn execute_local(
        &self,
        name: &str,
        input: Value,
        ctx: ToolContext,
    ) -> Result<ToolOutput> {
        let tool: Arc<dyn Tool> = self
            .tools
            .read()
            .await
            .get(name)
            .cloned()
            .with_context(|| format!("unknown tool `{name}`"))?;
        tool.execute(input, ctx).await
    }
}

/// `jcode server exec-worker`: the worker over this process's stdin/stdout.
pub async fn run_worker_stdio() -> Result<()> {
    run_worker(tokio::io::stdin(), tokio::io::stdout()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn retiring_worker_flushes_a_backpressured_terminal_reply_before_eof() {
        let (mut input, reader) = tokio::io::duplex(1024);
        let (writer, mut output) = tokio::io::duplex(1);
        let lifecycle = WorkerLifecycle::default();
        let retire = lifecycle.retire.clone();
        let mut worker = tokio::spawn(run_worker_bound(reader, writer, false, None, lifecycle));
        // An unsupported tool gives a deterministic terminal result without
        // invoking any local tools. Only one byte can reach the peer at a time.
        let call = serde_json::json!({
            "type": "call", "id": 7, "name": "unsupported", "input": {},
            "session_id": "s", "message_id": "m", "tool_call_id": "t"
        });
        input
            .write_all(format!("{call}\n").as_bytes())
            .await
            .unwrap();
        let mut bytes = vec![0];
        timeout(Duration::from_secs(5), output.read_exact(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        retire.cancel();
        tokio::time::pause();
        assert!(timeout(Duration::from_secs(1), &mut worker).await.is_err());
        tokio::time::resume();
        timeout(Duration::from_secs(5), output.read_to_end(&mut bytes))
            .await
            .unwrap()
            .unwrap();
        worker.await.unwrap().unwrap();
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!(matches!(
            serde_json::from_slice::<Frame>(&bytes).unwrap(),
            Frame::Result {
                id: 7,
                error: Some(_),
                ..
            }
        ));
    }
}
