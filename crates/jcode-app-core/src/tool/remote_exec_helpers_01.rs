// Purpose: Keep remote exec helpers in bounded source units.


/// Run a shell hook command inside the session's remote execution environment
/// so untrusted hook scripts never execute in a shared multi-tenant runtime.
pub async fn run_hook(
    session_id: &str,
    command: &str,
    stdin_json: &str,
    working_dir: Option<PathBuf>,
    timeout_ms: u64,
) -> Result<RemoteHookOutcome> {
    let (client, configured_dir) = client_for(session_id).await?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    client
        .pending_hook
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, tx);
    client
        .frames
        .send(Frame::RunHook {
            id,
            command: command.into(),
            stdin_json: stdin_json.into(),
            working_dir: configured_dir.or(working_dir),
            timeout_ms,
        })
        .map_err(|_| anyhow::anyhow!("execution worker disconnected"))?;
    rx.await
        .map_err(|_| anyhow::anyhow!("execution worker disconnected"))?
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
