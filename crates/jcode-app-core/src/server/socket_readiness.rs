// Purpose: Wait for a bounded connect and ping exchange on a specific socket.
// Invariants: Require a successful ping and bound both connection and response waits.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/socket_readiness.rs
// ├── crates/jcode-app-core/src/server/client_api.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/socket_readiness.rs
// ├── crates/jcode-app-core/src/server/reload_handoff.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// └── crates/jcode-app-core/src/server/socket_start.rs
use crate::server::Client;
use anyhow::Result;
use std::time::{Duration, Instant};

/// Wait until a server socket is connectable and responds to a ping.
pub async fn wait_for_server_ready(path: &std::path::Path, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Ok(Ok(mut client)) = tokio::time::timeout(
            Duration::from_millis(250),
            Client::connect_with_path(path.to_path_buf()),
        )
        .await
            && let Ok(Ok(true)) =
                tokio::time::timeout(Duration::from_millis(250), client.ping()).await
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    anyhow::bail!(
        "Timed out waiting for responsive server socket {}",
        path.display()
    );
}

async fn probe_server_ready(path: &std::path::Path, ping_timeout: Duration) -> bool {
    let Ok(Ok(mut client)) =
        tokio::time::timeout(ping_timeout, Client::connect_with_path(path.to_path_buf())).await
    else {
        return false;
    };

    matches!(
        tokio::time::timeout(ping_timeout, client.ping()).await,
        Ok(Ok(true))
    )
}

pub async fn is_server_ready(path: &std::path::Path) -> bool {
    probe_server_ready(path, Duration::from_millis(50)).await
}
