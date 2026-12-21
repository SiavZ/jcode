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
    if sandbox::managed(&session_id) {
        // This namespace can only be attached by a verified env start.
        return oneshot::channel().1;
    }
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
    if sandbox::managed(session_id) {
        return " Use the env tool with action=start to reconnect. Verify the previous outcome before retrying.".into();
    }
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

pub(super) async fn client_for(session_id: &str) -> Result<(Arc<Client>, Option<PathBuf>)> {
    if sandbox::managed(session_id) {
        return sandbox::client(session_id).context(sandbox::NO_ENV);
    }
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

pub(super) async fn client_for_once(session_id: &str) -> Result<(Arc<Client>, Option<PathBuf>)> {
    if session_id.starts_with(SWARM_CHILD_PREFIX) {
        let target = swarm_target(session_id)?;
        return swarm_worker(&target).context("swarm worker is offline");
    }
    let (pool_key, config) = match session_worker_config(session_id) {
        Target::Local => anyhow::bail!("no execution worker is configured for session"),
        Target::Offline => anyhow::bail!(
            "attached execution worker for session `{session_id}` disconnected.{}",
            env_hint(session_id)
        ),
        Target::Pool(key, config) => (key, config),
    };
    let mut pool = CLIENTS.lock().await;
    if let Some(client) = pool.get(pool_key)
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
    pool.insert(pool_key.to_owned(), Arc::clone(&client));
    Ok((client, config.working_dir))
}
