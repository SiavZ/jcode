// Purpose: Deduplicate pool handshakes, track failure cooldowns and remember servers requiring session ownership.
// Invariants: Cancel abandoned leaders without stranding waiters, cap retry backoff and exclude channel servers from sharing.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/client.rs
// ├── crates/jcode-base/src/mcp/client/handle.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/pool/tests.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-app-core/src/server/comm_control/assign.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_dependency.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/assign_next_metadata.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_def_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_hook_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_agent_policy_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/model_updates.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_session.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-app-core/src/tool/tests_part_05.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/manager/connect.rs
// ├── crates/jcode-base/src/mcp/manager/guidance.rs
// ├── crates/jcode-base/src/mcp/manager/scope_tests.rs
// ├── crates/jcode-base/src/mcp/manager_channel_tests.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/mcp/pool/sessions.rs
// ├── crates/jcode-base/src/mcp/pool/tests.rs
// └── crates/jcode-base/src/mcp/remote/reconnect_tests.rs
//! Shared MCP Server Pool
//!
//! Manages a global pool of MCP server processes that are shared across
//! all jcode sessions. Instead of each session spawning its own set of
//! MCP servers (N sessions × M servers = N×M processes), sessions share
//! a single pool (M processes total).
//!
//! Sessions get lightweight `McpHandle` clones that can send concurrent
//! requests to shared server processes. Request/response correlation by
//! ID ensures no interference between sessions.

use super::client::{McpClient, McpHandle};
use super::protocol::{McpConfig, McpServerConfig, McpToolDef};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Notify, RwLock};

const FAILED_CONNECT_RETRY_COOLDOWN: Duration = Duration::from_secs(30);
/// Repeated failures (e.g. `mcp-remote` stuck waiting for OAuth) back off
/// exponentially up to this cap instead of respawning `npx` every 30s.
const MAX_FAILED_CONNECT_RETRY_COOLDOWN: Duration = Duration::from_secs(30 * 60);

#[derive(Clone)]
struct FailedConnectRecord {
    message: String,
    failed_at: Instant,
    failures: u32,
}

impl FailedConnectRecord {
    fn cooldown(&self) -> Duration {
        failed_connect_cooldown(self.failures)
    }
}

fn failed_connect_cooldown(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(10);
    FAILED_CONNECT_RETRY_COOLDOWN
        .saturating_mul(1 << shift)
        .min(MAX_FAILED_CONNECT_RETRY_COOLDOWN)
}

enum ConnectAttempt {
    Connected,
    Leader(Arc<Notify>),
    Wait(Arc<Notify>),
}

type Connecting = Arc<Mutex<HashMap<String, Arc<Notify>>>>;

/// Servers found to declare `claude/channel`. Their identity is per session
/// (claude-peers registers one peer per process), so the pool refuses them
/// and each session runs its own copy.
static PER_SESSION_SERVERS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<String>>,
> = std::sync::LazyLock::new(Default::default);

/// Whether `name` was found to be a channel server that must run per session.
pub fn is_per_session_server(name: &str) -> bool {
    PER_SESSION_SERVERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(name)
}

fn per_session_error(name: &str) -> String {
    format!("MCP server '{name}' is a channel server and runs per session")
}

/// Clears a leader's `connecting` entry when its future is dropped mid-connect
/// (e.g. by an outer timeout), so waiters wake and later sessions can retry.
struct LeaderGuard {
    connecting: Connecting,
    name: String,
    notify: Option<Arc<Notify>>,
}

impl Drop for LeaderGuard {
    fn drop(&mut self) {
        let Some(notify) = self.notify.take() else {
            return;
        };
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let connecting = Arc::clone(&self.connecting);
        let name = std::mem::take(&mut self.name);
        runtime.spawn(async move {
            let mut map = connecting.lock().await;
            if map
                .get(&name)
                .is_some_and(|current| Arc::ptr_eq(current, &notify))
            {
                map.remove(&name);
            }
            drop(map);
            notify.notify_waiters();
        });
    }
}

/// Global shared pool of MCP server processes.
///
/// Only one pool exists per jcode daemon. It owns the child processes
/// and hands out cheap `McpHandle` clones to sessions.
pub struct SharedMcpPool {
    clients: Mutex<HashMap<String, McpClient>>,
    handles: RwLock<HashMap<String, McpHandle>>,
    config: RwLock<McpConfig>,
    /// Directory against which the pool's default config was resolved. Keep it
    /// stable across reloads because the daemon may serve sessions in many dirs.
    config_dir: Option<std::path::PathBuf>,
    ref_counts: Mutex<HashMap<String, usize>>,
    connecting: Connecting,
    last_errors: RwLock<HashMap<String, FailedConnectRecord>>,
}

mod sessions;

impl SharedMcpPool {
    /// Create a new shared pool with the given config
    pub fn new(config: McpConfig) -> Self {
        Self::new_for_dir(config, std::env::current_dir().ok())
    }

    pub(super) fn new_for_dir(config: McpConfig, config_dir: Option<std::path::PathBuf>) -> Self {
        Self {
            clients: Mutex::new(HashMap::new()),
            handles: RwLock::new(HashMap::new()),
            config: RwLock::new(config),
            config_dir,
            ref_counts: Mutex::new(HashMap::new()),
            connecting: Arc::default(),
            last_errors: RwLock::new(HashMap::new()),
        }
    }

    /// Create pool loading config from default locations
    pub fn from_default_config() -> Self {
        let config_dir = std::env::current_dir().ok();
        let config = McpConfig::load_for_dir(config_dir.as_deref());
        Self::new_for_dir(config, config_dir)
    }

    async fn begin_connect(&self, name: &str) -> ConnectAttempt {
        let mut connecting = self.connecting.lock().await;
        if let Some(notify) = connecting.get(name) {
            return ConnectAttempt::Wait(Arc::clone(notify));
        }

        {
            let mut handles = self.handles.write().await;
            if handles.get(name).is_some_and(|handle| !handle.is_closed()) {
                return ConnectAttempt::Connected;
            }
            handles.remove(name);
        }
        // Preserve reference counts held by existing sessions, but release the
        // dead transport before starting a fresh initialization handshake.
        self.clients.lock().await.remove(name);

        let notify = Arc::new(Notify::new());
        connecting.insert(name.to_string(), Arc::clone(&notify));
        ConnectAttempt::Leader(notify)
    }

    async fn finish_connect(&self, name: &str, notify: Arc<Notify>, result: Result<McpClient>) {
        match result {
            Ok(client) => {
                let handle = client.handle();
                {
                    let mut handles = self.handles.write().await;
                    handles.insert(name.to_string(), handle);
                }
                {
                    let mut clients = self.clients.lock().await;
                    clients.insert(name.to_string(), client);
                }
                {
                    let mut errors = self.last_errors.write().await;
                    errors.remove(name);
                }
            }
            Err(error) => {
                let mut errors = self.last_errors.write().await;
                let failures = errors.get(name).map_or(0, |r| r.failures) + 1;
                errors.insert(
                    name.to_string(),
                    FailedConnectRecord {
                        message: format!("{:#}", error),
                        failed_at: Instant::now(),
                        failures,
                    },
                );
            }
        }

        {
            let mut connecting = self.connecting.lock().await;
            if connecting
                .get(name)
                .map(|current| Arc::ptr_eq(current, &notify))
                .unwrap_or(false)
            {
                connecting.remove(name);
            }
        }

        notify.notify_waiters();
    }

    async fn ensure_connected(
        &self,
        name: String,
        config: McpServerConfig,
    ) -> std::result::Result<bool, String> {
        if is_per_session_server(&name) {
            return Err(per_session_error(&name));
        }
        if let Some(record) = self.recent_failure(&name).await {
            let retry_after = record
                .cooldown()
                .saturating_sub(record.failed_at.elapsed())
                .as_secs()
                .max(1);
            crate::logging::info(&format!(
                "MCP: Skipping reconnect to '{}' for {}s after recent failure",
                name, retry_after
            ));
            return Err(format!(
                "{} (retry suppressed for ~{}s after recent failure)",
                record.message, retry_after
            ));
        }

        match self.begin_connect(&name).await {
            ConnectAttempt::Connected => Ok(false),
            ConnectAttempt::Wait(notify) => {
                // Another session leads this handshake; never wait longer than
                // this server's own request budget for it.
                let limit = super::client::request_timeout_for(&config);
                if tokio::time::timeout(limit, self.wait_for_connect(&name, &notify))
                    .await
                    .is_err()
                {
                    return Err(format!(
                        "MCP server '{name}' is still connecting after {}s",
                        limit.as_secs()
                    ));
                }
                if self
                    .handles
                    .read()
                    .await
                    .get(&name)
                    .is_some_and(|handle| !handle.is_closed())
                {
                    Ok(false)
                } else {
                    let error = self
                        .last_errors
                        .read()
                        .await
                        .get(&name)
                        .map(|record| record.message.clone())
                        .unwrap_or_else(|| {
                            "Connection attempt did not produce a handle".to_string()
                        });
                    Err(error)
                }
            }
            ConnectAttempt::Leader(notify) => {
                let mut guard = LeaderGuard {
                    connecting: Arc::clone(&self.connecting),
                    name: name.clone(),
                    notify: Some(Arc::clone(&notify)),
                };
                let result = match McpClient::connect_pooled(
                    name.clone(),
                    &config,
                    self.config_dir.as_deref(),
                )
                .await
                {
                    Ok(mut client) if client.handle().is_channel_server() => {
                        client.shutdown().await;
                        PER_SESSION_SERVERS
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .insert(name.clone());
                        // Dropping the guard clears `connecting` and wakes waiters.
                        return Err(per_session_error(&name));
                    }
                    other => other,
                };
                let outcome = match &result {
                    Ok(_) => Ok(true),
                    Err(error) => Err(format!("{:#}", error)),
                };
                self.finish_connect(&name, notify, result).await;
                guard.notify = None;
                outcome
            }
        }
    }

    async fn wait_for_connect(&self, name: &str, notify: &Arc<Notify>) {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        // Registration must precede this check because notify_waiters does
        // not retain a permit when the leader finishes before we start waiting.
        if self
            .connecting
            .lock()
            .await
            .get(name)
            .is_some_and(|current| Arc::ptr_eq(current, notify))
        {
            notified.await;
        }
    }

    async fn recent_failure(&self, name: &str) -> Option<FailedConnectRecord> {
        if self
            .handles
            .read()
            .await
            .get(name)
            .is_some_and(|handle| !handle.is_closed())
        {
            return None;
        }

        self.last_errors
            .read()
            .await
            .get(name)
            .filter(|record| record.failed_at.elapsed() < record.cooldown())
            .cloned()
    }
}

/// Global pool singleton
static SHARED_POOL: tokio::sync::OnceCell<Arc<SharedMcpPool>> = tokio::sync::OnceCell::const_new();

/// Initialize the global shared MCP pool. Call once at daemon startup.
pub async fn init_shared_pool() -> Arc<SharedMcpPool> {
    SHARED_POOL
        .get_or_init(|| async {
            let pool = SharedMcpPool::from_default_config();
            Arc::new(pool)
        })
        .await
        .clone()
}

/// Get the global shared pool, if initialized.
pub fn get_shared_pool() -> Option<Arc<SharedMcpPool>> {
    SHARED_POOL.get().cloned()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn failed_connect_cooldown_grows_and_caps() {
        assert_eq!(failed_connect_cooldown(1), Duration::from_secs(30));
        assert_eq!(failed_connect_cooldown(2), Duration::from_secs(60));
        assert_eq!(failed_connect_cooldown(4), Duration::from_secs(240));
        assert_eq!(
            failed_connect_cooldown(50),
            MAX_FAILED_CONNECT_RETRY_COOLDOWN
        );
    }
}
