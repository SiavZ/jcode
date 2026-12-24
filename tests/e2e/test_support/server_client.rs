// Purpose: Wait for a test server, connect and subscribe a client, collect its events and clean up its sockets.
// Invariants: The readiness probe connection is dropped before a fresh client is returned. Every wait is bounded.
// Outbound module/file tree:
// tests/e2e/test_support/server_client.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── tests/e2e/test_support/mod.rs
use super::*;

pub(crate) fn reserve_tcp_port() -> Result<u16> {
    let listener = StdTcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

pub(crate) async fn wait_for_socket(path: &std::path::Path) -> Result<()> {
    let start = Instant::now();
    while !path.exists() {
        if start.elapsed() > Duration::from_secs(10) {
            anyhow::bail!("Server socket did not appear");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Ok(())
}

pub(crate) async fn wait_for_debug_socket_ready(path: &std::path::Path) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut last_error: Option<anyhow::Error> = None;
    loop {
        if Instant::now() >= deadline {
            if let Some(err) = last_error {
                return Err(err).context("debug socket never became responsive");
            }
            anyhow::bail!("debug socket never became responsive");
        }

        #[cfg(unix)]
        if !path.exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
            continue;
        }

        match debug_run_command(path.to_path_buf(), "server:info", None).await {
            Ok(_) => return Ok(()),
            Err(err) => {
                last_error = Some(err);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

pub(crate) async fn wait_for_server_ready(
    socket_path: &std::path::Path,
    debug_socket_path: &std::path::Path,
) -> Result<()> {
    let _client = wait_for_server_client(socket_path).await?;
    wait_for_debug_socket_ready(debug_socket_path).await
}

pub(crate) async fn wait_for_tcp_port(port: u16) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    anyhow::bail!("Gateway TCP port {} did not open", port)
}

pub(crate) async fn collect_until_done_unix(
    client: &mut server::Client,
    target_id: u64,
) -> Result<Vec<ServerEvent>> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let event = timeout(Duration::from_secs(1), client.read_event()).await??;
        let is_done = matches!(event, ServerEvent::Done { id } if id == target_id);
        events.push(event);
        if is_done {
            return Ok(events);
        }
    }
    let seen = events
        .iter()
        .map(|event| format!("{event:?}"))
        .collect::<Vec<_>>()
        .join(" | ");
    anyhow::bail!(
        "timed out waiting for done event {target_id} over unix socket; seen events: {seen}"
    )
}

pub(crate) async fn collect_until_history_unix(
    client: &mut server::Client,
    target_id: u64,
) -> Result<Vec<ServerEvent>> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let event = timeout(Duration::from_secs(1), client.read_event()).await??;
        let is_target_history = matches!(event, ServerEvent::History { id, .. } if id == target_id);
        events.push(event);
        if is_target_history {
            return Ok(events);
        }
    }
    anyhow::bail!("timed out waiting for history event {target_id} over unix socket")
}

pub(crate) async fn wait_for_server_client(
    socket_path: &std::path::Path,
) -> Result<server::Client> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match server::Client::connect_with_path(socket_path.to_path_buf()).await {
            Ok(mut client) => {
                let ping_deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < ping_deadline {
                    match client.ping().await {
                        Ok(true) => {
                            // A pre-subscribe Ping is handled as a one-shot lightweight
                            // request so it does not allocate a live session. Drop that
                            // readiness probe connection and return a fresh client for the
                            // actual test Subscribe/Resume flow.
                            drop(client);
                            return server::Client::connect_with_path(socket_path.to_path_buf())
                                .await;
                        }
                        Ok(false) => continue,
                        Err(_) => break,
                    }
                }
                if Instant::now() >= deadline {
                    anyhow::bail!(
                        "server socket connected at {} but never became responsive",
                        socket_path.display()
                    );
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(err) if Instant::now() < deadline => {
                let _ = err;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(err) => return Err(err),
        }
    }
}

pub(crate) async fn subscribe_client(client: &mut server::Client) -> Result<()> {
    let subscribe_id = client.subscribe().await?;
    let _ = collect_until_done_unix(client, subscribe_id).await?;
    Ok(())
}

pub(crate) async fn wait_for_subscribed_server_client(
    socket_path: &std::path::Path,
) -> Result<server::Client> {
    let mut client = wait_for_server_client(socket_path).await?;
    subscribe_client(&mut client).await?;
    Ok(client)
}

pub(crate) fn abort_server_and_cleanup<T>(
    server_handle: &tokio::task::JoinHandle<T>,
    socket_path: &std::path::Path,
    debug_socket_path: &std::path::Path,
) {
    server_handle.abort();
    let _ = std::fs::remove_file(socket_path);
    let _ = std::fs::remove_file(debug_socket_path);
}
