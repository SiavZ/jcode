// Purpose: Own the persistent sleep override for active work and restore it on release or stale owner recovery.
// Invariants: Journal original settings before blocking sleep and retain recovery state after failed restoration.
// Outbound module/file tree:
// crates/jcode-companion/src/lid_override.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-companion/src/lid_override/backend.rs
// ├── crates/jcode-companion/src/lid_override/tests.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/lid_override.rs
// ├── crates/jcode-companion/src/lib.rs
// ├── crates/jcode-companion/src/lid_override/tests.rs
// └── crates/jcode-companion/src/server.rs
//! Temporarily keep the machine awake when the lid closes on macOS and Windows.
//!
//! Linux gets lid-close blocking for free: `systemd-inhibit` accepts
//! `handle-lid-switch` as a lock that is released when the helper dies. macOS and
//! Windows have no equivalent per-process lock. On those platforms the only way to
//! stop a lid close from sleeping the machine is to change a persistent system
//! setting and change it back afterwards:
//!
//! * macOS: `pmset -a disablesleep 1`. This needs root, so jcode runs it through
//!   `sudo -n` and never prompts. Users who want this opt in with a sudoers rule
//!   (see [`MACOS_SUDOERS_HINT`]). Without it the override is skipped and a
//!   message is logged once.
//! * Windows: the active power plan's "lid close action" (`LIDACTION`) for both
//!   AC and battery is set to "Do nothing". Standard users can change their
//!   active plan, so no elevation is needed.
//!
//! Because these settings outlive the process, the original values are saved to
//! `~/.jcode/lid_override.json` *before* anything is changed. That file is the
//! crash-recovery journal: if the owning process dies (crash, `kill -9`, power
//! loss) the next jcode process that sees a journal with a dead owner restores
//! the saved values. The daemon checks this on every reconcile tick, so a stale
//! override is repaired within seconds of a daemon starting.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

const JOURNAL_FILE: &str = "lid_override.json";

/// Shown when macOS cannot run `pmset` without a password.
pub const MACOS_SUDOERS_HINT: &str = "To let jcode keep your Mac awake with the lid closed while it works, \
run `sudo visudo -f /etc/sudoers.d/jcode-pmset` and add: \
`%admin ALL=(root) NOPASSWD: /usr/bin/pmset -a disablesleep 0, /usr/bin/pmset -a disablesleep 1`. \
Set `[power].block_lid_close = false` to silence this message.";

mod backend;
use backend::platform_backend;
pub use backend::{LidBackend, LidSnapshot};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    owner_pid: u32,
    snapshot: LidSnapshot,
}

/// Crash-safe owner of the persistent lid override.
pub struct LidOverride {
    backend: Box<dyn LidBackend + Send>,
    journal_path: PathBuf,
    pid: u32,
    is_alive: fn(u32) -> bool,
    /// Whether this process currently holds the override.
    engaged: bool,
    /// Set after a failure so we do not retry every tick.
    disabled: bool,
    /// Whether the failure has been logged, so each turn does not repeat it.
    warned: bool,
}

impl LidOverride {
    /// Build the override for this platform, or `None` where it is not needed
    /// (Linux handles the lid via `systemd-inhibit`) or not supported.
    pub fn for_current_platform() -> Option<Self> {
        let backend = platform_backend()?;
        let journal_path = match jcode_base::storage::jcode_dir() {
            Ok(dir) => dir.join(JOURNAL_FILE),
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "lid_override: cannot resolve recovery journal: {error}"
                ));
                return None;
            }
        };
        // A sandboxed JCODE_HOME (tests, isolated profiles) must never touch
        // machine-wide power settings.
        if jcode_base::storage::running_with_sandboxed_home() {
            return None;
        }
        Some(Self::new(
            backend,
            journal_path,
            std::process::id(),
            jcode_base::platform::is_process_running,
        ))
    }

    fn new(
        backend: Box<dyn LidBackend + Send>,
        journal_path: PathBuf,
        pid: u32,
        is_alive: fn(u32) -> bool,
    ) -> Self {
        Self {
            backend,
            journal_path,
            pid,
            is_alive,
            engaged: false,
            disabled: false,
            warned: false,
        }
    }

    pub fn is_engaged(&self) -> bool {
        self.engaged
    }

    /// Reconcile the override with the desired state. Cheap when nothing
    /// changes: a single file-existence check.
    pub fn set_active(&mut self, active: bool) {
        if active && !self.disabled {
            if !self.engaged
                && let Err(error) = self.engage()
            {
                self.disabled = true;
                if !self.warned {
                    self.warned = true;
                    jcode_base::logging::warn(&format!(
                        "lid_override: could not block sleep on lid close: {error}"
                    ));
                    if cfg!(target_os = "macos") {
                        jcode_base::logging::warn(MACOS_SUDOERS_HINT);
                    }
                }
            }
        } else {
            if !active {
                // Let a later turn try again, e.g. after the user adds the
                // sudoers rule or toggles the config back on.
                self.disabled = false;
            }
            self.disengage();
            self.recover_stale();
        }
    }

    fn engage(&mut self) -> io::Result<()> {
        match self.read_journal() {
            Some(journal) if journal.owner_pid == self.pid => {
                // Same PID: this process re-exec'd itself (daemon hot reload)
                // while engaged. The journal already holds the true originals.
                self.backend.block(&journal.snapshot)?;
                self.engaged = true;
                return Ok(());
            }
            Some(journal) if (self.is_alive)(journal.owner_pid) => {
                // Another live jcode process owns the override, so the lid is
                // already blocked. Leave it alone.
                return Ok(());
            }
            Some(journal) => {
                self.restore_journal(&journal)?;
            }
            None => {}
        }

        let snapshot = self.backend.snapshot()?;
        // Journal first, so a crash between these steps can always be undone.
        write_journal(
            &self.journal_path,
            &Journal {
                owner_pid: self.pid,
                snapshot: snapshot.clone(),
            },
        )?;
        if let Err(error) = self.backend.block(&snapshot) {
            // Keep the recovery journal if rollback fails so another run can restore it.
            if let Err(restore_error) = self.backend.restore(&snapshot) {
                return Err(io::Error::new(
                    error.kind(),
                    format!("lid override failed: {error}; rollback failed: {restore_error}"),
                ));
            }
            if let Err(cleanup_error) = std::fs::remove_file(&self.journal_path)
                && cleanup_error.kind() != io::ErrorKind::NotFound
            {
                jcode_base::logging::warn(&format!(
                    "lid_override: rollback succeeded but journal cleanup failed: {cleanup_error}"
                ));
            }
            return Err(error);
        }
        self.engaged = true;
        jcode_base::logging::info("lid_override: lid close will not sleep while jcode is working");
        Ok(())
    }

    fn disengage(&mut self) {
        if !self.engaged {
            return;
        }
        self.engaged = false;
        match self.read_journal() {
            Some(journal) if journal.owner_pid == self.pid => {
                if let Err(error) = self.restore_journal(&journal) {
                    jcode_base::logging::warn(&format!(
                        "lid_override: failed to restore lid settings: {error}"
                    ));
                } else {
                    jcode_base::logging::info("lid_override: restored original lid settings");
                }
            }
            _ => {}
        }
    }

    /// Restore settings left behind by a jcode process that died while holding
    /// the override.
    pub fn recover_stale(&mut self) {
        let Some(journal) = self.read_journal() else {
            return;
        };
        if journal.owner_pid == self.pid && self.engaged {
            return;
        }
        if journal.owner_pid != self.pid && (self.is_alive)(journal.owner_pid) {
            return;
        }
        match self.restore_journal(&journal) {
            Ok(()) => jcode_base::logging::info(&format!(
                "lid_override: restored lid settings left by exited process {}",
                journal.owner_pid
            )),
            Err(error) => jcode_base::logging::warn(&format!(
                "lid_override: failed to restore stale lid settings: {error}"
            )),
        }
    }

    fn restore_journal(&self, journal: &Journal) -> io::Result<()> {
        self.backend.restore(&journal.snapshot)?;
        match std::fs::remove_file(&self.journal_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn read_journal(&self) -> Option<Journal> {
        let bytes = match std::fs::read(&self.journal_path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "lid_override: cannot read recovery journal: {error}"
                ));
                return None;
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(journal) => Some(journal),
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "lid_override: ignoring unreadable journal {}: {error}",
                    self.journal_path.display()
                ));
                None
            }
        }
    }
}

impl Drop for LidOverride {
    fn drop(&mut self) {
        self.disengage();
    }
}

/// Restore the lid settings if this process owns the override. For exit paths
/// that call `std::process::exit` and therefore skip destructors.
pub fn release_for_exiting_process() {
    let Some(mut lid) = LidOverride::for_current_platform() else {
        return;
    };
    if lid
        .read_journal()
        .is_some_and(|journal| journal.owner_pid == lid.pid)
    {
        lid.engaged = true;
        lid.disengage();
    }
}

fn write_journal(path: &Path, journal: &Journal) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(journal).map_err(io::Error::other)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests;
