// Purpose: Track running servers, session ownership and one-shot server name repairs by socket.
// Invariants: Serialize registry updates, discard dead processes and keep only the newest registration sharing a socket.
// Outbound module/file tree:
// crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/registry_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/registry.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/registry_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── src/cli/commands/server_control.rs
// ├── src/cli/dispatch/default_launch.rs
// └── src/cli/tui_launch.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]

//! Server registry for multi-server architecture
//!
//! Tracks running servers in `~/.jcode/servers.json` for discovery by clients.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::fs;

use crate::storage::jcode_dir;

/// Information about a running server
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    /// Full server ID (e.g., "server_blazing_1705012345678")
    pub id: String,
    /// Short name (e.g., "blazing")
    pub name: String,
    /// Icon for display (e.g., "🔥")
    pub icon: String,
    /// Socket path
    pub socket: PathBuf,
    /// Debug socket path
    pub debug_socket: PathBuf,
    /// Git hash of the binary
    pub git_hash: String,
    /// Version string (e.g., "v0.1.123")
    pub version: String,
    /// Process ID
    pub pid: u32,
    /// When the server started (ISO 8601)
    pub started_at: String,
    /// Session names currently on this server
    #[serde(default)]
    pub sessions: Vec<String>,
}

impl ServerInfo {
    /// Display name with icon (e.g., "🔥 blazing")
    pub fn display_name(&self) -> String {
        format!("{} {}", self.icon, self.name)
    }
}

/// The server registry file
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServerRegistry {
    /// Friendly-name keys, or immutable IDs when friendly names collide.
    #[serde(flatten)]
    pub servers: HashMap<String, ServerInfo>,
}

impl ServerRegistry {
    /// Load the registry from disk
    pub async fn load() -> Result<Self> {
        let path = registry_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }

        let content = fs::read_to_string(&path).await?;
        let registry: Self = serde_json::from_str(&content)?;
        Ok(registry)
    }

    /// Save the registry to disk
    pub async fn save(&self) -> Result<()> {
        let path = registry_path()?;
        crate::storage::write_json_secret(&path, self)
    }

    /// Register a server
    pub fn register(&mut self, info: ServerInfo) {
        self.servers = std::mem::take(&mut self.servers)
            .into_values()
            .filter(|existing| existing.id != info.id && existing.socket != info.socket)
            .map(|existing| (existing.id.clone(), existing))
            .collect();
        self.servers.insert(info.id.clone(), info);
        self.refresh_keys();
    }

    fn refresh_keys(&mut self) {
        let mut names = HashMap::new();
        let ids: std::collections::HashSet<_> =
            self.servers.values().map(|info| info.id.clone()).collect();
        for existing in self.servers.values() {
            *names.entry(existing.name.clone()).or_insert(0) += 1;
        }
        // Old daemons unregister by name. Neither colliding daemon may own that key.
        let existing = std::mem::take(&mut self.servers);
        for info in existing.into_values() {
            let key =
                if names[&info.name] == 1 && (!ids.contains(&info.name) || info.name == info.id) {
                    &info.name
                } else {
                    &info.id
                };
            self.servers.insert(key.clone(), info);
        }
    }

    /// Unregister only the daemon with this immutable ID, including legacy entries.
    pub fn unregister(&mut self, id: &str) {
        self.servers.retain(|_, info| info.id != id);
        self.refresh_keys();
    }

    /// Resolve an immutable ID or an unambiguous friendly name.
    pub fn find_by_name(&self, name: &str) -> Option<&ServerInfo> {
        if let Some(info) = self.servers.values().find(|info| info.id == name) {
            return Some(info);
        }
        let mut matches = self.servers.values().filter(|info| info.name == name);
        let info = matches.next()?;
        matches.next().is_none().then_some(info)
    }

    /// Get all servers sorted by started_at (newest first)
    pub fn servers_by_time(&self) -> Vec<&ServerInfo> {
        let mut servers: Vec<_> = self.servers.values().collect();
        servers.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        servers
    }

    /// Clean up stale entries (servers that are no longer running or have been superseded).
    ///
    /// Socket path ownership is managed by the server process itself. Registry
    /// cleanup must not unlink those paths because a new live server can reuse
    /// the same published socket after a reboot or reload while an older
    /// registry entry still references it.
    pub async fn cleanup_stale(&mut self) -> Result<Vec<String>> {
        let (registry, removed) = update_registry(Self::remove_stale).await?;
        *self = registry;
        Ok(removed)
    }

    fn remove_stale(&mut self) -> Vec<String> {
        let mut removed = Vec::new();

        // First pass: remove entries whose process is dead
        let names: Vec<_> = self.servers.keys().cloned().collect();
        for name in &names {
            if let Some(info) = self.servers.get(name) {
                let pid = info.pid;
                if !is_process_running(pid) {
                    removed.push(name.clone());
                    self.servers.remove(name);
                }
            }
        }

        // Second pass: if multiple entries share the same socket path (happens
        // after server exec/reload), keep only the newest one.
        let remaining: Vec<_> = self.servers.keys().cloned().collect();
        let mut socket_to_newest: std::collections::HashMap<PathBuf, (String, String)> =
            std::collections::HashMap::new();
        for name in &remaining {
            if let Some(info) = self.servers.get(name) {
                let entry = socket_to_newest
                    .entry(info.socket.clone())
                    .or_insert_with(|| (name.clone(), info.started_at.clone()));
                if info.started_at > entry.1 {
                    *entry = (name.clone(), info.started_at.clone());
                }
            }
        }
        for name in &remaining {
            if let Some(info) = self.servers.get(name)
                && let Some((newest_name, _)) = socket_to_newest.get(&info.socket)
                && newest_name != name
            {
                removed.push(name.clone());
                self.servers.remove(name);
            }
        }

        self.refresh_keys();
        removed
    }

    /// Add a session to a server
    pub fn add_session(&mut self, server_name: &str, session_name: &str) {
        let id = self.find_by_name(server_name).map(|info| info.id.clone());
        if let Some(info) = self
            .servers
            .values_mut()
            .find(|info| Some(&info.id) == id.as_ref())
            && !info.sessions.contains(&session_name.to_string())
        {
            info.sessions.push(session_name.to_string());
        }
    }

    /// Remove a session from a server
    pub fn remove_session(&mut self, server_name: &str, session_name: &str) {
        let id = self.find_by_name(server_name).map(|info| info.id.clone());
        if let Some(info) = self
            .servers
            .values_mut()
            .find(|info| Some(&info.id) == id.as_ref())
        {
            info.sessions.retain(|s| s != session_name);
        }
    }
}

async fn update_registry<T>(
    change: impl FnOnce(&mut ServerRegistry) -> T,
) -> Result<(ServerRegistry, T)> {
    let path = registry_path()?;
    fs::create_dir_all(path.parent().context("No registry directory")?).await?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    crate::platform::set_permissions_owner_only(&path.with_extension("lock"))?;
    let started = std::time::Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                anyhow::ensure!(started.elapsed().as_secs() < 30, "Server registry busy");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    let mut registry = ServerRegistry::load().await?;
    let result = change(&mut registry);
    registry.save().await?;
    Ok((registry, result))
}

/// Publish this daemon without replacing another writer's registry snapshot.
pub async fn register_server(info: ServerInfo) -> Result<()> {
    update_registry(|registry| {
        registry.remove_stale();
        registry.register(info);
    })
    .await?;
    Ok(())
}

fn name_repair_path(socket: &std::path::Path) -> Result<PathBuf> {
    use sha2::Digest;
    let key = sha2::Sha256::digest(socket.as_os_str().as_encoded_bytes());
    Ok(jcode_dir()?
        .join("server-name-repairs")
        .join(format!("{key:x}.json")))
}

fn valid_repair_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.trim_matches(['-', '.']) == name
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.')
}

/// Stage one verified daemon's friendly-name repair for its next same-PID handoff.
pub async fn stage_server_name_repair(expected: &ServerInfo, name: &str) -> Result<()> {
    anyhow::ensure!(valid_repair_name(name), "Invalid server repair name");
    update_registry(|registry| -> Result<()> {
        let info = registry
            .servers
            .values()
            .find(|info| {
                info.id == expected.id && info.pid == expected.pid && info.socket == expected.socket
            })
            .context("Server identity changed before name repair")?;
        anyhow::ensure!(is_process_running(info.pid), "Server is no longer running");
        anyhow::ensure!(
            !registry.servers.values().any(|other| other.id != info.id
                && other.name == name
                && is_process_running(other.pid)),
            "Server repair name is already in use"
        );
        let mut repaired = info.clone();
        repaired.name = name.to_string();
        repaired.icon = crate::id::server_icon(name).to_string();
        crate::storage::write_json_secret(&name_repair_path(&info.socket)?, &repaired)
    })
    .await?
    .1
}

/// Consume the staged repair only in the daemon's state-preserving replacement.
pub fn take_server_name_repair(expected: &ServerInfo) -> Result<Option<ServerInfo>> {
    let path = name_repair_path(&expected.socket)?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    std::fs::remove_file(path)?;
    let repaired: ServerInfo = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        valid_repair_name(&repaired.name),
        "Invalid server repair name"
    );
    anyhow::ensure!(
        repaired.id == expected.id
            && repaired.pid == expected.pid
            && repaired.pid == std::process::id()
            && repaired.socket == expected.socket,
        "Stale server name repair does not match this daemon"
    );
    let registry: ServerRegistry = serde_json::from_slice(&std::fs::read(registry_path()?)?)?;
    anyhow::ensure!(
        !registry
            .servers
            .values()
            .any(|other| other.id != expected.id
                && other.name == repaired.name
                && is_process_running(other.pid)),
        "Server repair name is already in use"
    );
    Ok(Some(repaired))
}

/// Get the path to the registry file
pub fn registry_path() -> Result<PathBuf> {
    Ok(jcode_dir()?.join("servers.json"))
}

/// Get the socket directory path
pub fn socket_dir() -> Result<PathBuf> {
    Ok(crate::storage::runtime_dir().join("jcode"))
}

/// Get the socket path for a named server
pub fn server_socket_path(name: &str) -> PathBuf {
    socket_dir()
        .map(|d| d.join(format!("{}.sock", name)))
        .unwrap_or_else(|_| std::env::temp_dir().join(format!("jcode-{}.sock", name)))
}

/// Get the debug socket path for a named server
pub fn server_debug_socket_path(name: &str) -> PathBuf {
    socket_dir()
        .map(|d| d.join(format!("{}-debug.sock", name)))
        .unwrap_or_else(|_| std::env::temp_dir().join(format!("jcode-{}-debug.sock", name)))
}

/// Check if a process is still running
fn is_process_running(pid: u32) -> bool {
    crate::platform::is_process_running(pid)
}

/// Unregister a server from the registry
pub async fn unregister_server(id: &str) -> Result<()> {
    update_registry(|registry| registry.unregister(id)).await?;
    Ok(())
}

/// List all running servers
pub async fn list_servers() -> Result<Vec<ServerInfo>> {
    let (registry, _) = update_registry(ServerRegistry::remove_stale).await?;
    Ok(registry.servers_by_time().into_iter().cloned().collect())
}

/// Best-effort sync lookup for a server by socket path.
///
/// This is used by client-side window title code before the async runtime is fully
/// established or in synchronous spawn helpers.
pub fn find_server_by_socket_sync(socket: &std::path::Path) -> Option<ServerInfo> {
    let path = registry_path().ok()?;
    let content = std::fs::read_to_string(path).ok()?;
    let registry: ServerRegistry = serde_json::from_str(&content).ok()?;
    registry
        .servers
        .values()
        .find(|info| info.socket == socket)
        .cloned()
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod registry_tests;
