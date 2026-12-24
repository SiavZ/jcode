// Purpose: Send debug socket commands and wait for the expected connected clients.
// Invariants: Every wait is bounded and reports what it last observed.
// Outbound module/file tree:
// tests/e2e/test_support/debug_commands.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── tests/e2e/test_support/mod.rs
use super::*;

pub(crate) async fn wait_for_default_connected_client_session(
    debug_socket_path: &std::path::Path,
) -> Result<String> {
    wait_for_connected_client_session(debug_socket_path, Duration::from_secs(10)).await
}

pub(crate) async fn debug_create_headless_session_with_command(
    debug_socket_path: std::path::PathBuf,
    command: &str,
) -> Result<String> {
    let mut debug_client = server::Client::connect_debug_with_path(debug_socket_path).await?;
    let request_id = debug_client.debug_command(command, None).await?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let event =
            tokio::time::timeout(Duration::from_secs(1), debug_client.read_event()).await??;
        match event {
            ServerEvent::Ack { .. } => continue,
            ServerEvent::DebugResponse { id, ok, output } if id == request_id => {
                if !ok {
                    anyhow::bail!("create_session debug command failed: {}", output);
                }
                let value: serde_json::Value = serde_json::from_str(&output)?;
                let session_id = value
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("missing session_id in debug response"))?;
                return Ok(session_id.to_string());
            }
            _ => {}
        }
    }

    anyhow::bail!("Timed out waiting for create_session debug response")
}

pub(crate) async fn debug_create_headless_session(
    debug_socket_path: std::path::PathBuf,
) -> Result<String> {
    debug_create_headless_session_with_command(debug_socket_path, "create_session").await
}

pub(crate) async fn debug_run_command(
    debug_socket_path: std::path::PathBuf,
    command: &str,
    session_id: Option<&str>,
) -> Result<String> {
    let mut debug_client = server::Client::connect_debug_with_path(debug_socket_path).await?;
    let request_id = debug_client.debug_command(command, session_id).await?;

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen_events = Vec::new();
    while Instant::now() < deadline {
        let event =
            match tokio::time::timeout(Duration::from_secs(1), debug_client.read_event()).await {
                Ok(Ok(event)) => event,
                Ok(Err(err)) => return Err(err),
                Err(_) => continue,
            };
        match event {
            ServerEvent::Ack { .. } => continue,
            ServerEvent::DebugResponse { id, ok, output } if id == request_id => {
                if !ok {
                    anyhow::bail!("debug command failed: {}", output);
                }
                return Ok(output);
            }
            ServerEvent::Error { id, message, .. } if id == request_id => {
                anyhow::bail!("debug command error: {}", message);
            }
            other => {
                seen_events.push(format!("{other:?}"));
            }
        }
    }

    anyhow::bail!(
        "Timed out waiting for debug command response: {command}. Seen events: {}",
        if seen_events.is_empty() {
            "<none>".to_string()
        } else {
            seen_events.join(" | ")
        }
    )
}

pub(crate) async fn debug_run_command_json(
    debug_socket_path: std::path::PathBuf,
    command: &str,
    session_id: Option<&str>,
) -> Result<serde_json::Value> {
    let output = debug_run_command(debug_socket_path, command, session_id).await?;
    Ok(serde_json::from_str(&output)?)
}

pub(crate) fn client_id_map(
    client_map: &serde_json::Value,
) -> Result<std::collections::HashMap<String, String>> {
    let clients = client_map
        .get("clients")
        .and_then(|value| value.as_array())
        .context("clients:map missing clients array")?;
    let mut mapping = std::collections::HashMap::new();
    for client in clients {
        let session_id = client
            .get("session_id")
            .and_then(|value| value.as_str())
            .context("clients:map entry missing session_id")?;
        let client_id = client
            .get("client_id")
            .and_then(|value| value.as_str())
            .context("clients:map entry missing client_id")?;
        mapping.insert(session_id.to_string(), client_id.to_string());
    }
    Ok(mapping)
}

pub(crate) fn percentile_ms(sorted: &[u128], percentile: usize) -> u128 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * percentile) / 100;
    sorted[idx]
}

pub(crate) async fn wait_for_connected_client_session(
    debug_socket_path: &std::path::Path,
    timeout: Duration,
) -> Result<String> {
    let deadline = Instant::now() + timeout;
    let mut last_observation = "clients:map never returned a connected client".to_string();

    while Instant::now() < deadline {
        match tokio::time::timeout(
            Duration::from_millis(750),
            debug_run_command(debug_socket_path.to_path_buf(), "clients:map", None),
        )
        .await
        {
            Ok(Ok(output)) => {
                let value: serde_json::Value = serde_json::from_str(&output)?;
                if let Some(session_id) = value
                    .get("clients")
                    .and_then(|v| v.as_array())
                    .and_then(|clients| clients.first())
                    .and_then(|client| client.get("session_id"))
                    .and_then(|v| v.as_str())
                {
                    return Ok(session_id.to_string());
                }
                last_observation = output;
            }
            Ok(Err(err)) => {
                last_observation = err.to_string();
            }
            Err(_) => {
                last_observation = "clients:map timed out".to_string();
            }
        }

        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!(
        "Timed out waiting for self-dev client to connect: {}",
        last_observation
    )
}

pub(crate) async fn wait_for_debug_client_count(
    debug_socket_path: &std::path::Path,
    expected_count: usize,
    timeout: Duration,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let mut last_count = None;

    while Instant::now() < deadline {
        let client_map =
            debug_run_command_json(debug_socket_path.to_path_buf(), "clients:map", None).await?;
        let count = client_map
            .get("count")
            .and_then(|value| value.as_u64())
            .context("clients:map missing count")? as usize;
        if count == expected_count {
            return Ok(());
        }
        last_count = Some(count);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!(
        "timed out waiting for client count {}; last observed {:?}",
        expected_count,
        last_count
    )
}
