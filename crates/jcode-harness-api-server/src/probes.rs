// Purpose: Read native capabilities and user connection presence through separate ping connections.
// Invariants: Require a correlated pong within 500 ms and clear presence on failure without touching the attached stream.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// └── crates/jcode-harness-api-server/src/session_presence_tests.rs
use crate::framing::{read_frame, write_json_line};
use anyhow::Context;
use jcode_transport::Stream;
use serde_json::Value;
use tokio::io::BufReader;

async fn ping(socket: &std::path::Path, probe: &str) -> anyhow::Result<Value> {
    let mut stream = Stream::connect(socket)
        .await
        .with_context(|| format!("connect {probe} probe"))?;
    write_json_line(&mut stream, &serde_json::json!({"type":"ping", "id":0})).await?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    read_frame(&mut reader, &mut line).await?;
    let reply: Value =
        serde_json::from_str(&line).with_context(|| format!("parse {probe} pong"))?;
    if reply["type"] != "pong" || reply["id"] != 0 {
        anyhow::bail!("{probe} probe received an uncorrelated reply");
    }
    Ok(reply)
}

/// Capabilities the native daemon advertises in its ping reply. `None` means
/// the probe failed, not that the daemon advertised no capabilities.
///
/// Probe only an old, universally supported control request on a disposable
/// connection. Older daemons close that connection after ping, and may close
/// connections receiving unknown requests. Never probe on the session stream.
pub(super) async fn daemon_capabilities(socket: &std::path::Path) -> Option<Vec<String>> {
    let probe = async {
        let reply = ping(socket, "capability").await?;
        Ok::<_, anyhow::Error>(
            reply["capabilities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|cap| cap.as_str().map(str::to_string))
                .collect(),
        )
    };
    match tokio::time::timeout(std::time::Duration::from_millis(500), probe).await {
        Ok(Ok(capabilities)) => Some(capabilities),
        Ok(Err(error)) => {
            eprintln!("Harness capability probe failed: {error:#}");
            None
        }
        Err(_) => {
            eprintln!("Harness capability probe timed out");
            None
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DaemonUserConnections {
    pub(super) session_ids: std::collections::HashSet<String>,
    pub(super) session_dirs: std::collections::BTreeMap<String, String>,
}

/// Fresh source-daemon connections. A disposable Ping never subscribes,
/// resumes, or creates a session. Failed snapshots clear connection presence.
pub(super) async fn daemon_user_connections(socket: &std::path::Path) -> DaemonUserConnections {
    let probe = async {
        let reply = ping(socket, "presence").await?;
        // Older daemons do not advertise connection presence.
        if reply["user_connected_session_ids"].is_null() {
            return Ok(DaemonUserConnections::default());
        }
        let ids: Vec<String> = serde_json::from_value(reply["user_connected_session_ids"].clone())
            .context("parse connected session IDs")?;
        let session_ids: std::collections::HashSet<String> =
            ids.into_iter().filter(|id| !id.is_empty()).collect();
        let session_dirs = if reply["user_connected_session_dirs"].is_null() {
            std::collections::BTreeMap::new()
        } else {
            serde_json::from_value::<std::collections::BTreeMap<String, String>>(
                reply["user_connected_session_dirs"].clone(),
            )
            .unwrap_or_else(|error| {
                eprintln!("Harness connected session directories unavailable: {error}");
                std::collections::BTreeMap::new()
            })
            .into_iter()
            .filter(|(id, dir)| session_ids.contains(id) && !dir.trim().is_empty())
            .collect()
        };
        Ok::<_, anyhow::Error>(DaemonUserConnections {
            session_ids,
            session_dirs,
        })
    };
    match tokio::time::timeout(std::time::Duration::from_millis(500), probe).await {
        Ok(Ok(presence)) => presence,
        Ok(Err(error)) => {
            eprintln!("Harness presence snapshot unavailable: {error:#}");
            DaemonUserConnections::default()
        }
        Err(_) => {
            eprintln!("Harness presence probe timed out, clearing connection presence");
            DaemonUserConnections::default()
        }
    }
}
