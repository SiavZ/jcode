// Purpose: Persist canary history, crashes and session-bound activation or rollback state.
// Invariants: Allow backup recovery for normal loads, require the primary for pruning and check the session before rollback.
// Outbound module/file tree:
// crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// └── crates/jcode-build-support/src/version_gc.rs
use crate::{
    BinaryChoice, BuildInfo, CanaryStatus, CrashInfo, PendingActivation, acquire_build_store_lock,
    manifest_path, update_current_symlink, update_launcher_symlink_to_current,
    update_shared_server_symlink,
};
use anyhow::{Context, Result};
use chrono::Utc;
use jcode_storage as storage;
use serde::{Deserialize, Serialize};

/// Manifest tracking build versions and their status
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BuildManifest {
    /// Current stable build hash (known good)
    pub stable: Option<String>,
    /// Current canary build hash (being tested)
    pub canary: Option<String>,
    /// Session ID testing the canary build
    pub canary_session: Option<String>,
    /// Status of canary testing
    pub canary_status: Option<CanaryStatus>,
    /// History of recent builds
    #[serde(default)]
    pub history: Vec<BuildInfo>,
    /// Last crash information (if canary crashed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_crash: Option<CrashInfo>,
    /// Pending activation being validated across reload/resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_activation: Option<PendingActivation>,
}

impl BuildManifest {
    /// Load manifest from disk
    pub fn load() -> Result<Self> {
        let path = manifest_path()?;
        if path.exists() {
            let bytes = std::fs::read(&path)?;
            match serde_json::from_slice(&bytes) {
                Ok(manifest) => Ok(manifest),
                Err(primary_error) => {
                    // Recover for callers without turning an older backup into deletion authority.
                    let backup = path.with_extension("bak");
                    let bytes = std::fs::read(&backup).with_context(|| {
                        format!(
                            "Corrupt build manifest at {}: {primary_error}",
                            path.display()
                        )
                    })?;
                    let manifest = serde_json::from_slice(&bytes).with_context(|| {
                        format!("Corrupt build manifest backup at {}", backup.display())
                    })?;
                    jcode_logging::warn(
                        "Using build manifest backup; damaged primary remains preserved",
                    );
                    Ok(manifest)
                }
            }
        } else {
            Ok(Self::default())
        }
    }

    pub(crate) fn load_for_pruning() -> Result<Self> {
        // A recovered backup can omit a newer rollback target from the primary.
        match std::fs::read(manifest_path()?) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Save manifest to disk
    pub fn save(&self) -> Result<()> {
        let _store_lock = acquire_build_store_lock()?;
        let path = manifest_path()?;
        storage::write_json(&path, self)
    }

    /// Check if we should use stable or canary for a given session
    pub fn binary_for_session(&self, session_id: &str) -> BinaryChoice {
        // If this session is the canary tester, use canary
        if let Some(ref canary_session) = self.canary_session
            && canary_session == session_id
            && let Some(ref canary) = self.canary
        {
            return BinaryChoice::Canary(canary.clone());
        }
        // Otherwise use stable
        if let Some(ref stable) = self.stable {
            BinaryChoice::Stable(stable.clone())
        } else {
            BinaryChoice::Current
        }
    }

    /// Start canary testing for a session
    pub fn start_canary(&mut self, hash: &str, session_id: &str) -> Result<()> {
        self.canary = Some(hash.to_string());
        self.canary_session = Some(session_id.to_string());
        self.canary_status = Some(CanaryStatus::Testing);
        self.save()
    }

    /// Mark canary as passed
    pub fn mark_canary_passed(&mut self) -> Result<()> {
        self.canary_status = Some(CanaryStatus::Passed);
        self.save()
    }

    /// Mark canary as failed
    pub fn mark_canary_failed(&mut self) -> Result<()> {
        self.canary_status = Some(CanaryStatus::Failed);
        self.save()
    }

    /// Record a crash
    pub fn record_crash(
        &mut self,
        hash: &str,
        exit_code: i32,
        stderr: &str,
        diff: Option<String>,
    ) -> Result<()> {
        self.last_crash = Some(CrashInfo {
            build_hash: hash.to_string(),
            exit_code,
            stderr: stderr.chars().take(4096).collect(), // Truncate
            crashed_at: Utc::now(),
            diff,
        });
        self.canary_status = Some(CanaryStatus::Failed);
        self.save()
    }

    /// Clear crash info after it's been handled
    pub fn clear_crash(&mut self) -> Result<()> {
        self.last_crash = None;
        self.save()
    }

    pub fn set_pending_activation(&mut self, activation: PendingActivation) -> Result<()> {
        self.pending_activation = Some(activation);
        self.save()
    }

    pub fn clear_pending_activation(&mut self) -> Result<()> {
        self.pending_activation = None;
        self.save()
    }

    /// Add build to history
    pub fn add_to_history(&mut self, info: BuildInfo) -> Result<()> {
        // Keep last 20 builds
        self.history.insert(0, info);
        self.history.truncate(20);
        self.save()
    }
}

pub fn complete_pending_activation_for_session(session_id: &str) -> Result<Option<String>> {
    let _store_lock = acquire_build_store_lock()?;
    let mut manifest = BuildManifest::load()?;
    let Some(pending) = manifest.pending_activation.clone() else {
        return Ok(None);
    };
    if pending.session_id != session_id {
        return Ok(None);
    }

    manifest.canary = Some(pending.new_version.clone());
    manifest.canary_session = Some(session_id.to_string());
    manifest.canary_status = Some(CanaryStatus::Passed);
    manifest.pending_activation = None;
    manifest.last_crash = None;
    manifest.save()?;
    Ok(Some(pending.new_version))
}

pub fn rollback_pending_activation_for_session(session_id: &str) -> Result<Option<String>> {
    let _store_lock = acquire_build_store_lock()?;
    let mut manifest = BuildManifest::load()?;
    let Some(pending) = manifest.pending_activation.clone() else {
        return Ok(None);
    };
    if pending.session_id != session_id {
        return Ok(None);
    }

    if let Some(previous) = pending.previous_current_version.as_deref() {
        update_current_symlink(previous)?;
        update_launcher_symlink_to_current()?;
    }
    if let Some(previous) = pending.previous_shared_server_version.as_deref() {
        update_shared_server_symlink(previous)?;
    }
    manifest.canary_status = Some(CanaryStatus::Failed);
    manifest.pending_activation = None;
    manifest.save()?;
    Ok(Some(pending.new_version))
}
