//! Purpose: Serialize durable gateway registry mutations and publish committed snapshots.
//! Invariants: Registry persistence completes before watch publication and failed writes do not publish success.
//! Outbound module/file tree:
//! crates/jcode-base/src/gateway/authority.rs
//! ├── crates/jcode-base/src/gateway/registry.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/storage.rs
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/gateway/authority.rs
//! ├── crates/jcode-base/src/gateway.rs
//! ├── crates/jcode-base/src/gateway/control.rs
//! ├── crates/jcode-base/src/gateway/http.rs
//! ├── crates/jcode-base/src/gateway/lifecycle_tests.rs
//! └── crates/jcode-base/src/gateway/relay.rs
use super::DeviceRegistry;
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

#[derive(Clone)]
pub(super) struct Authority {
    path: PathBuf,
    revision: watch::Sender<Arc<DeviceRegistry>>,
}

impl Authority {
    pub(super) fn new(path: PathBuf) -> Result<Self> {
        let registry = load(&path)?;
        let (revision, _) = watch::channel(Arc::new(registry));
        Ok(Self { path, revision })
    }

    pub(super) fn subscribe(&self) -> Result<watch::Receiver<Arc<DeviceRegistry>>> {
        // Subscribe before loading. A concurrent refresh cannot disappear between
        // the initial authorization and the relay starting to wait for changes.
        let receiver = self.revision.subscribe();
        self.refresh()?;
        Ok(receiver)
    }

    pub(super) fn refresh(&self) -> Result<()> {
        // A busy writer leaves the last complete snapshot in force. Retry on
        // the next tick rather than blocking or dropping unrelated devices.
        let Some(_lock) = try_lock(&self.path)? else {
            return Ok(());
        };
        let registry = load(&self.path)?;
        self.publish(registry);
        Ok(())
    }

    fn publish(&self, registry: DeviceRegistry) {
        self.revision.send_if_modified(|current| {
            let unchanged = match (
                serde_json::to_vec(current.as_ref()),
                serde_json::to_vec(&registry),
            ) {
                (Ok(current), Ok(next)) => current == next,
                (Err(error), _) | (_, Err(error)) => {
                    crate::logging::warn(&format!(
                        "gateway: cannot compare registry snapshots: {error}"
                    ));
                    false
                }
            };
            if unchanged {
                false
            } else {
                *current = Arc::new(registry);
                true
            }
        });
    }

    /// For async callers. The wait for another process and the disk work run on
    /// a blocking thread, never on one that serves other connections.
    pub(super) async fn update_off_runtime<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut DeviceRegistry) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let authority = self.clone();
        tokio::task::spawn_blocking(move || authority.update(change)).await?
    }

    /// For callers that are not async. The daemon runs some of them on a runtime
    /// worker, so that worker's other tasks move to another thread first.
    pub(super) fn update<T>(
        &self,
        change: impl FnOnce(&mut DeviceRegistry) -> Result<T>,
    ) -> Result<T> {
        crate::util::run_blocking_io(|| {
            let _lock = lock(&self.path)?;
            let mut registry = load(&self.path)?;
            let result = change(&mut registry)?;
            registry.persist_at(&self.path)?;
            self.publish(registry);
            Ok(result)
        })
    }

    pub(super) async fn monitor(&self) {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(100));
        loop {
            interval.tick().await;
            if let Err(error) = self.refresh() {
                // Fail closed while storage is unreadable. A subsequent successful
                // read restores admission for devices still present on disk.
                self.publish(DeviceRegistry::default());
                crate::logging::warn(&format!("Gateway registry refresh failed: {error}"));
            }
        }
    }
}

pub(super) fn path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("devices.json"))
}

pub(super) fn load(path: &Path) -> Result<DeviceRegistry> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).context("Invalid gateway device registry")?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(DeviceRegistry::default()),
        Err(error) => Err(error.into()),
    }
}

/// Waits for a brief holder, such as the monitor of another process. Blocks its
/// thread, so only [`Authority::update`] calls it.
fn lock(path: &Path) -> Result<std::fs::File> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    loop {
        if let Some(file) = try_lock(path)? {
            return Ok(file);
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "Gateway registry busy; retry the operation"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn try_lock(path: &Path) -> Result<Option<std::fs::File>> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    // std file locks are shared by every cooperating process, including CLI
    // revocation and pairing. Closing this owned file releases the lock.
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

pub(super) fn revoke(path: PathBuf, target: &str) -> Result<Vec<String>> {
    Authority::new(path)?.update(|registry| {
        let mut removed = Vec::new();
        // Prefer a unique immutable ID. Names may intentionally match several
        // devices, preserving the documented exact-name revoke behavior.
        let by_id = registry.devices.iter().any(|device| device.id == target);
        registry.devices.retain(|device| {
            let matches = if by_id {
                device.id == target
            } else {
                device.name == target
            };
            if matches {
                removed.push(device.name.clone());
            }
            !matches
        });
        Ok(removed)
    })
}
