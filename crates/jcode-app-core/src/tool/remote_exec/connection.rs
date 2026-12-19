// Purpose: Attach reverse-connected worker streams as named session environments and spawn or reuse worker clients that route frames to pending calls.
// Invariants: A new environment becomes active only when none is active, it is the active one reconnecting or the active one is offline, and a disconnect fails every pending call, probe and hook.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/environments.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

/// Attach a reverse-connected stream (for example, an upgraded TCP/WebSocket
/// connection from a local machine behind NAT) as the execution worker for
/// `session_id`.
pub async fn attach_session_worker_stream<R, W>(
    session_id: impl Into<String>,
    reader: R,
    writer: W,
    working_dir: Option<PathBuf>,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let _disconnected =
        attach_named_session_worker_stream(session_id, None, None, reader, writer, working_dir)
            .await;
}

/// Like [`attach_session_worker_stream`], but registers the stream as the
/// named execution environment `env_name` (for example the user's laptop
/// hostname or `jcode-cloud`). A session can hold several environments; the
/// active one receives routed tool calls and the `env` tool switches between
/// them or waits for one to come back online.
pub async fn attach_named_session_worker_stream<R, W>(
    session_id: impl Into<String>,
    env_name: Option<String>,
    client_env: Option<String>,
    reader: R,
    writer: W,
    working_dir: Option<PathBuf>,
) -> tokio::sync::oneshot::Receiver<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let session_id = session_id.into();
    let announced = env_name
        .map(|n| sanitize_env_name(&n))
        .filter(|n| !n.is_empty());
    let name = announced
        .clone()
        .unwrap_or_else(|| DEFAULT_ENV_NAME.to_string());
    let (client, disconnected) = spawn_client_io(reader, writer, None, announced, client_env);
    let config = SessionWorkerConfig {
        command: String::new(),
        working_dir,
    };
    let make_active = {
        let mut envs = SESSION_ENVS.lock().unwrap_or_else(|e| e.into_inner());
        let entry = envs.entry(session_id.clone()).or_default();
        entry.envs.insert(
            name.clone(),
            EnvSlot {
                config: config.clone(),
                client: Some(Arc::clone(&client)),
                connected_at: Some(std::time::SystemTime::now()),
            },
        );
        // Become active when nothing is active, when this is the active env
        // reconnecting, or when the active env is offline (failover only
        // happens to an environment that is actually reachable).
        let take = match entry.active.as_deref() {
            None => true,
            Some(active) if active == name => true,
            Some(active) => !entry.envs.get(active).is_some_and(EnvSlot::online),
        };
        if take {
            entry.active = Some(name.clone());
        }
        take
    };
    if make_active {
        {
            let mut map = SESSION_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(session_id.clone(), config);
        }
        let mut pool = CLIENTS.lock().await;
        pool.insert(session_id, client);
    }
    ENV_CHANGED.notify_waiters();
    disconnected
}

/// Short guidance appended to disconnect errors so the agent can pick a
/// sensible next step instead of retrying blindly.
pub(super) fn env_hint(session_id: &str) -> String {
    let envs = list_envs(session_id);
    if envs.is_empty() {
        return String::new();
    }
    let others: Vec<String> = envs
        .iter()
        .filter(|e| !e.active)
        .map(|e| {
            format!(
                "{} ({})",
                e.name,
                if e.online { "online" } else { "offline" }
            )
        })
        .collect();
    let mut hint = String::from(
        " The execution environment is offline. Use the `env` tool: action=wait blocks (no tokens used) until it reconnects",
    );
    if others.is_empty() {
        hint.push('.');
    } else {
        hint.push_str(&format!(
            ", or action=switch to another environment: {}.",
            others.join(", ")
        ));
    }
    hint.push_str(" A command that was in flight may or may not have completed.");
    hint
}

fn fail_all(pending: &Pending, pending_env: &PendingEnv, pending_hook: &PendingHook, reason: &str) {
    let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
    for (_, tx) in pending.drain() {
        if tx.send(Err(anyhow::anyhow!("{reason}"))).is_err() {
            crate::logging::debug("Execution worker failure receiver already dropped");
        }
    }
    let mut pending_env = pending_env.lock().unwrap_or_else(|e| e.into_inner());
    for (_, tx) in pending_env.drain() {
        if tx.send(Err(anyhow::anyhow!("{reason}"))).is_err() {
            crate::logging::debug("Remote event receiver disconnected before delivery");
        }
    }
    let mut pending_hook = pending_hook.lock().unwrap_or_else(|e| e.into_inner());
    for (_, tx) in pending_hook.drain() {
        if tx.send(Err(anyhow::anyhow!("{reason}"))).is_err() {
            crate::logging::debug("Remote event receiver disconnected before delivery");
        }
    }
}

fn spawn_client_io<R, W>(
    reader: R,
    mut writer: W,
    child: Option<tokio::process::Child>,
    announced_name: Option<String>,
    client_env: Option<String>,
) -> (Arc<Client>, tokio::sync::oneshot::Receiver<()>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let inference = PendingStreams::default();
    let pending: Pending = Arc::default();
    let pending_env: PendingEnv = Arc::default();
    let pending_hook: PendingHook = Arc::default();
    let alive = Arc::new(AtomicBool::new(true));
    let reader_alive = Arc::clone(&alive);
    let (frames, mut outgoing) = mpsc::unbounded_channel::<Frame>();

    // The writer task owns the optional child, so closing the channel ends the worker.
    let mut writer_task = tokio::spawn(async move {
        let _child = child;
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

    let reader_pending = Arc::clone(&pending);
    let reader_env = Arc::clone(&pending_env);
    let reader_hook = Arc::clone(&pending_hook);
    let (eof, disconnected) = tokio::sync::oneshot::channel();
    let streams = inference.clone();
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        let writer_result = loop {
            let line = tokio::select! {
                result = &mut writer_task => break result,
                line = lines.next_line() => line,
            };
            let Ok(Some(line)) = line else {
                writer_task.abort();
                break writer_task.await;
            };
            match serde_json::from_str::<Frame>(&line) {
                Ok(Frame::InferEvent { id, event }) => streams.event(id, *event),
                Ok(Frame::InferEnd { id, error }) => streams.end(id, error),
                Ok(Frame::Result {
                    id,
                    output,
                    title,
                    metadata,
                    images,
                    error,
                }) => {
                    let tx = reader_pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id);
                    if let Some(tx) = tx
                        && tx
                            .send(match error {
                                Some(error) => Err(anyhow::anyhow!("{error}")),
                                None => Ok(Some(ToolOutput {
                                    output,
                                    title,
                                    metadata,
                                    images: images
                                        .into_iter()
                                        .map(|image| ToolImage {
                                            media_type: image.media_type,
                                            data: image.data,
                                            label: image.label,
                                        })
                                        .collect(),
                                })),
                            })
                            .is_err()
                    {
                        crate::logging::debug(&format!(
                            "Execution result receiver dropped for call {id}"
                        ));
                    }
                }
                Ok(Frame::HandoffRequest { id }) => {
                    if let Some(tx) = reader_pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&id)
                        && tx.send(Ok(None)).is_err()
                    {
                        crate::logging::debug("Execution handoff receiver dropped");
                    }
                }
                Ok(Frame::EnvInfo { id, info }) => {
                    if let Some(tx) = reader_env
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                        && tx.send(Ok(info)).is_err()
                    {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                }
                Ok(Frame::HookResult { id, outcome }) => {
                    if let Some(tx) = reader_hook
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                        && tx.send(Ok(outcome)).is_err()
                    {
                        crate::logging::debug("Remote event receiver disconnected before delivery");
                    }
                }
                Ok(Frame::OutputChunk { id, stream, data }) => {
                    crate::logging::debug(&format!(
                        "Execution worker chunk call={id} stream={stream} bytes={}",
                        data.len()
                    ));
                }
                _ => {}
            }
        };
        if let Err(error) = writer_result
            && !error.is_cancelled()
        {
            crate::logging::warn("Execution worker writer task panicked");
        }
        reader_alive.store(false, Ordering::Relaxed);
        streams.disconnect();
        ENV_CHANGED.notify_waiters();
        fail_all(
            &reader_pending,
            &reader_env,
            &reader_hook,
            "execution worker disconnected",
        );
        drop(eof);
    });

    (
        Arc::new(Client {
            inference,
            announced_name,
            client_env,
            frames,
            alive,
            pending,
            pending_env,
            pending_hook,
        }),
        disconnected,
    )
}

pub(super) async fn client_for(session_id: &str) -> Result<(Arc<Client>, Option<PathBuf>)> {
    if session_id.starts_with(SWARM_CHILD_PREFIX) {
        return swarm_client(session_id).await;
    }
    match client_for_once(session_id).await {
        Err(error) if worker_required(session_id) => {
            // The device is offline. Wait (no tokens) for it to reattach,
            // then retry once; never run on the runtime host instead.
            match wait_for_env(session_id, None, REQUIRED_WORKER_RECONNECT_WAIT).await {
                EnvWaitOutcome::Online(_) => client_for_once(session_id).await,
                EnvWaitOutcome::TimedOut => Err(error.context(
                    "the execution environment for this session is offline, so the call was not run. \
                     Use the `env` tool with action=wait to block until it reconnects.",
                )),
            }
        }
        other => other,
    }
}

async fn client_for_once(session_id: &str) -> Result<(Arc<Client>, Option<PathBuf>)> {
    if session_id.starts_with(SWARM_CHILD_PREFIX) {
        let target = swarm_target(session_id)?;
        return swarm_worker(&target).context("swarm worker is offline");
    }
    let has_dedicated = SESSION_WORKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains_key(session_id);
    let pool_key = if has_dedicated {
        session_id.to_string()
    } else {
        GLOBAL_POOL_KEY.to_string()
    };
    let config = session_worker_config(session_id)
        .context("no execution worker is configured for session")?;
    let mut pool = CLIENTS.lock().await;
    if let Some(client) = pool.get(&pool_key)
        && !client.frames.is_closed()
        && client.alive.load(Ordering::Relaxed)
    {
        return Ok((Arc::clone(client), config.working_dir));
    }
    let command = config.command;
    if command.trim().is_empty() {
        anyhow::bail!(
            "attached execution worker for session `{session_id}` disconnected.{}",
            env_hint(session_id)
        );
    }
    let mut child = jcode_env::tokio_command("sh")
        .arg("-c")
        .arg(&command)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("could not start execution worker `{command}`"))?;
    let stdin = child.stdin.take().context("worker has no stdin")?;
    let stdout = child.stdout.take().context("worker has no stdout")?;
    let (client, _) = spawn_client_io(stdout, stdin, Some(child), None, None);
    pool.insert(pool_key, Arc::clone(&client));
    Ok((client, config.working_dir))
}
