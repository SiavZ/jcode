//! Purpose: Launch a local MCP child and route its stdio streams to the shared handle.
//! Invariants: Only interactive connections allow implicit browser launch. EOF closes the handle and clears waiters under the same lock.
//! Outbound module/file tree:
//! crates/jcode-base/src/mcp/client/stdio.rs
//! ├── crates/jcode-base/src/inherited_children.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/mcp/child_env.rs
//! ├── crates/jcode-base/src/mcp/client.rs
//! ├── crates/jcode-base/src/mcp/client/handle.rs
//! ├── external: anyhow [runtime]
//! ├── external: jcode_env [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]

use super::child_env::is_sensitive_inherited_env_key;
use super::*;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

impl McpClient {
    pub(super) async fn connect_stdio(
        name: String,
        config: &McpServerConfig,
        working_dir: Option<&std::path::Path>,
        #[cfg_attr(not(unix), allow(unused_variables))] pooled: bool,
    ) -> Result<Self> {
        let working_dir = working_dir.filter(|dir| dir.is_dir());
        crate::logging::info(&format!(
            "MCP: Connecting to '{}' ({} {:?}) cwd={:?}",
            name, config.command, config.args, working_dir
        ));

        // Credentials must be opted into an MCP server explicitly through its
        // config. The long-lived jcode daemon contains provider credentials in
        // its process environment, and blindly inheriting them exposes those
        // credentials to every configured MCP executable (issue #771).
        let inherited: HashMap<String, String> = jcode_env::vars().collect();
        let mut env = mcp_child_env(inherited, &config.env);
        let interactive = INTERACTIVE_CONNECT.try_with(|v| *v).unwrap_or(false);
        if !interactive {
            suppress_browser_launch(&mut env, &config.env);
        }

        // An MCP child shared between terminals must not inherit a particular
        // terminal's private routing. An explicitly configured value still wins.
        #[cfg(unix)]
        let listener = if pooled && !interactive {
            shared_stdio::remove_private_routing(&mut env, &config.env);
            match shared_stdio::elect(&name, config, &env).await {
                Ok(shared_stdio::Endpoint::Peer(stream)) => {
                    return Self::attach_peer(name, config, stream).await;
                }
                Ok(shared_stdio::Endpoint::Owner(listener)) => Some(listener),
                Err(error) => {
                    crate::logging::debug(&format!("MCP: using daemon-local stdio: {error}"));
                    None
                }
            }
        } else {
            None
        };

        let mut command = jcode_env::tokio_command(&config.command);
        // Use exactly the filtered environment, not the overlay on top of the
        // original process environment (which would undo removed entries).
        // Non-UTF-8 entries cannot be in `env`; pass them unless the name is a
        // credential.
        command.env_clear();
        for (key, value) in jcode_env::vars_os() {
            if (key.to_str().is_none() || value.to_str().is_none())
                && !key.to_str().is_some_and(is_sensitive_inherited_env_key)
            {
                command.env(key, value);
            }
        }
        command
            .args(&config.args)
            .envs(&env)
            .env(crate::inherited_children::MCP_CHILD_MARKER_ENV, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // Own process group so shutdown also stops `npx` wrapper descendants
        // (node), which otherwise outlive the wrapper and keep running.
        #[cfg(unix)]
        command.process_group(0);
        if let Some(dir) = working_dir {
            command.current_dir(dir);
        }
        let mut child = command
            .spawn()
            .with_context(|| format!("Failed to spawn MCP server: {}", config.command))?;

        let stdin = child.stdin.take().context("No stdin")?;
        let stdout = child.stdout.take().context("No stdout")?;
        let stderr = child.stderr.take().context("No stderr")?;

        // Spawn stderr reader
        let server_name = name.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            crate::logging::warn(&format!(
                                "MCP [{}] stderr: {}",
                                server_name, trimmed
                            ));
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let (handle, reader, _) = Self::stream_handle(&name, config, stdin, stdout);
        let mut client = Self {
            handle,
            backend: Backend::Stdio(child),
            #[cfg(unix)]
            relay: None,
        };

        client
            .initialize()
            .await
            .with_context(|| format!("MCP server '{}' failed to initialize", name))?;

        client
            .handle
            .refresh_tools()
            .await
            .with_context(|| format!("MCP server '{}' failed to list tools", name))?;
        // Channel servers carry a per-session identity, so never lend them.
        #[cfg(unix)]
        if let Some(listener) = listener
            && !client.handle.is_channel_server()
        {
            client.relay = Some(listener.serve(client.handle(), reader));
        }
        #[cfg(not(unix))]
        drop(reader);

        crate::logging::info(&format!(
            "MCP: Connected to '{}' with {} tools",
            name,
            client.handle.tools().len()
        ));

        Ok(client)
    }

    /// Route newline-delimited JSON-RPC over any byte stream to a new handle.
    /// Returns the reader task (ends at EOF) and the writer's abort handle.
    pub(super) fn stream_handle(
        name: &str,
        config: &McpServerConfig,
        mut stdin: impl tokio::io::AsyncWrite + Unpin + Send + 'static,
        stdout: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    ) -> (
        McpHandle,
        tokio::task::JoinHandle<()>,
        tokio::task::AbortHandle,
    ) {
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (writer_tx, mut writer_rx) = mpsc::channel::<String>(32);

        // Spawn writer task
        let writer = tokio::spawn(async move {
            while let Some(msg) = writer_rx.recv().await {
                if stdin.write_all(msg.as_bytes()).await.is_err() {
                    break;
                }
                if stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        // Spawn reader task
        let handle = McpHandle::new(name, config, pending, Arc::default(), writer_tx);
        let reader_capabilities = Arc::clone(&handle.capabilities);
        let reader_route = Arc::clone(&handle.channel_route);
        let pending_clone = Arc::clone(&handle.pending);
        let closed_clone = Arc::clone(&handle.closed);
        let reader_name = name.to_owned();
        let mut reader = BufReader::new(stdout);
        let reader = tokio::spawn(async move {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) => {
                        crate::logging::debug(&format!("MCP [{}]: stdout EOF", reader_name));
                        break;
                    }
                    Ok(_) => {
                        if let Ok(response) = serde_json::from_str::<JsonRpcResponse>(&line) {
                            if let Some(id) = response.id {
                                let mut pending = pending_clone.lock().await;
                                if let Some(tx) = pending.remove(&id) {
                                    // The caller may have cancelled while the reply was in flight.
                                    drop(tx.send(response));
                                }
                            } else {
                                handle_server_notification(
                                    &reader_name,
                                    &line,
                                    &reader_capabilities,
                                    &reader_route,
                                );
                            }
                        } else {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() {
                                crate::logging::debug(&format!(
                                    "MCP [{}] non-JSON output: {}",
                                    reader_name, trimmed
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        crate::logging::warn(&format!("MCP [{}] read error: {}", reader_name, e));
                        break;
                    }
                }
            }
            // Server can never reply now: drop in-flight senders, fail later requests fast.
            let mut pending = pending_clone.lock().await;
            closed_clone.store(true, Ordering::SeqCst);
            pending.clear();
        });

        (handle, reader, writer.abort_handle())
    }
}

tokio::task_local! {
    /// Set while a user explicitly asked to connect a server. Background
    /// auto-connects (daemon startup, session start) leave it unset.
    static INTERACTIVE_CONNECT: bool;
}

/// Run `fut` as a user-initiated connect, allowing MCP children (for example
/// `mcp-remote`) to open an OAuth browser window.
pub async fn interactive_connect<F: std::future::Future>(fut: F) -> F::Output {
    INTERACTIVE_CONNECT.scope(true, fut).await
}

/// Background auto-connects must never pop browser windows. `mcp-remote` and
/// similar wrappers open an OAuth page whenever tokens are missing, which made
/// every reboot spawn a pile of sign-in tabs. Hide the graphical session and
/// point `BROWSER` at a no-op so openers fail and the server reports an auth
/// error instead. Explicitly configured env values are respected.
pub(super) fn suppress_browser_launch(
    env: &mut HashMap<String, String>,
    explicit: &HashMap<String, String>,
) {
    for key in ["DISPLAY", "WAYLAND_DISPLAY"] {
        if !explicit.contains_key(key) {
            env.remove(key);
        }
    }
    if !explicit.contains_key("BROWSER") {
        env.insert("BROWSER".to_string(), "true".to_string());
    }
}
