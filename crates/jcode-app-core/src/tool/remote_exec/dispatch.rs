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

// Keep pool selection and command provenance in a single registry snapshot.
pub(super) enum Target<'a> {
    Local,
    Offline,
    Pool(&'a str, SessionWorkerConfig),
}

pub(super) fn session_worker_config(session_id: &str) -> Target<'_> {
    let registered = SESSION_WORKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned();
    let route = policy::select(
        policy::scoped(session_id),
        worker_required(session_id),
        WORKER_MODE.load(Ordering::Relaxed),
        registered.as_ref().map(|cfg| cfg.command.is_empty()),
    );
    match route {
        policy::Route::Local => Target::Local,
        policy::Route::Offline => Target::Offline,
        policy::Route::Attached | policy::Route::DedicatedCommand => match registered {
            Some(cfg) => Target::Pool(session_id, cfg),
            None => Target::Offline,
        },
        policy::Route::Default => match worker_command() {
            Some(command) => Target::Pool(
                GLOBAL_POOL_KEY,
                SessionWorkerConfig {
                    command,
                    working_dir: jcode_env::var_os(WORKDIR_ENV).map(PathBuf::from),
                },
            ),
            None => Target::Local,
        },
    }
}

/// Observe the live dedicated client in the dispatch pool, without starting a
/// worker or turning an anonymous slot's display label into a machine name.
pub(crate) async fn selected_worker_usage(
    session_id: &str,
    submitting_env: Option<&str>,
) -> (Option<String>, Option<bool>) {
    let client = if sandbox::managed(session_id) {
        sandbox::client(session_id).map(|(client, _)| client)
    } else if session_id.starts_with(SWARM_CHILD_PREFIX) {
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
    let owner = Arc::new(crate::background::ToolHandoff::default());
    let timeout = input.get("timeout").and_then(Value::as_u64);
    // Never report a background task, or let it follow a later binding,
    // if there was no worker when the model actually requested Bash.
    let submitted =
        if sandbox::managed(&ctx.session_id) || ctx.session_id.starts_with(SWARM_CHILD_PREFIX) {
            Some(owner.scope(submit_call("bash", input.take(), ctx)).await?)
        } else {
            None
        };
    let task_ctx = ctx.clone();
    let handle = tokio::spawn(owner.scope(async move {
        let work = async {
            match submitted {
                Some(request) => receive_call(request, &task_ctx.session_id).await,
                None => call("bash", input, &task_ctx).await,
            }
        };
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
    let request = submit_call(name, input, ctx).await?;
    receive_call(request, &ctx.session_id).await
}

async fn submit_call(name: &str, input: Value, ctx: &ToolContext) -> Result<transport::Request> {
    let (client, configured_dir) = client_for(&ctx.session_id).await?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    client.submit(Frame::Call {
        id,
        name: name.into(),
        input,
        session_id: ctx.session_id.clone(),
        message_id: ctx.message_id.clone(),
        tool_call_id: ctx.tool_call_id.clone(),
        working_dir: configured_dir.or_else(|| ctx.working_dir.clone()),
        outer_handoff: crate::background::ToolHandoff::current_owner().is_some(),
    })
}

async fn receive_call(mut request: transport::Request, session_id: &str) -> Result<ToolOutput> {
    // A submitted call may already have changed the workspace. Neither a
    // disconnect nor a late reply authorizes the next inference to repeat it.
    let unknown = |err: anyhow::Error| {
        anyhow::Error::new(UnknownToolOutcome::new(format!(
            "{err}.{}",
            env_hint(session_id)
        )))
    };
    let mut frame = request.recv(TOOL_REPLY_TIMEOUT).await.map_err(unknown)?;
    // The worker relays its foreground deadline before the final result. From
    // then on the call's background owner, not the reply deadline, bounds it.
    while let Frame::HandoffRequest { .. } = frame {
        crate::background::ToolHandoff::request_handoff();
        frame = request
            .recv(std::time::Duration::MAX)
            .await
            .map_err(unknown)?;
    }
    let Frame::Result {
        output,
        title,
        metadata,
        images,
        error,
        ..
    } = frame
    else {
        return Err(UnknownToolOutcome::new("wrong tool result kind").into());
    };
    if let Some(error) = error {
        return Err(anyhow::Error::msg(error));
    }
    Ok(ToolOutput {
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
    })
}

/// Probe the remote execution environment's OS, arch, hostname, cwd, and git branch.
pub async fn probe_env(session_id: &str, working_dir: Option<PathBuf>) -> Result<WorkerEnvInfo> {
    let (client, configured_dir) = client_for(session_id).await?;
    let mut request = client.submit(Frame::ProbeEnv {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        working_dir: configured_dir.or(working_dir),
    })?;
    let Frame::EnvInfo { info, .. } = request.recv(std::time::Duration::from_secs(15)).await?
    else {
        anyhow::bail!("wrong worker environment response");
    };
    Ok(info)
}
